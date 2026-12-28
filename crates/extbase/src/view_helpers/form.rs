//! `f:form` and `f:form.validationResults`.

use std::rc::Rc;

use typo3_authentication::security::RequestToken;
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{
    Exception, Invocation, ScopedVariableProvider, StandardVariableProvider, TagBased, ViewHelper,
};
use typo3_fluid_typo3::context::request_of;
use typo3_fluid_typo3::php::{hsc, implode_attributes, to_int, value_to_bytes, value_to_string};
use typo3_php::array::{ArrayPath, array_merge_recursive};
use typo3_php::operators::to_array;
use typo3_php::{Array, Value};

use super::action::strings;
use super::field::{FORM, prefix_field_name, render_hidden_identity_field};
use super::{
    ExtbaseView, Result, argument, argument_default, optional, runtime, string, tag_based,
};
use crate::domain_object;
use crate::error::ErrorResult;
use crate::mvc::extension_service::plugin_namespace;
use crate::mvc::{ActionTarget, HashScope, UriBuilder, append_hmac};
use crate::property::trusted_properties;

const CHECKBOX: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\CheckboxViewHelper";

/// A ViewHelper that extends `FormViewHelper`.
pub trait FormExtension {
    fn class_name(&self) -> &'static str;

    /// `getFormObjectName()`.
    fn object_name(&self, this: &Invocation) -> Result<Value>;

    /// `renderHiddenReferrerFields()`.
    fn hidden_fields(&self, this: &Invocation) -> Result<String>;
}

/// `f:form`.
pub struct Form {
    tag: TagBased,
    extension: Option<Rc<dyn FormExtension>>,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            tag: TagBased::new("form"),
            extension: None,
        }
    }
}

impl Form {
    pub fn extended(extension: Rc<dyn FormExtension>) -> Self {
        Self {
            extension: Some(extension),
            ..Self::default()
        }
    }
}

/// `<input type="hidden">` as `f:form` writes it.
fn hidden_field(this: &Invocation, name: &str, value: &str) -> Result<String> {
    Ok(format!(
        "<input type=\"hidden\" name=\"{}\" value=\"{}\" {}>",
        hsc(&prefix_field_name(this, name)?),
        hsc(value),
        ending_slash(this)
    ))
}

/// `shouldUseXHtmlSlash()`.
pub(super) fn ending_slash(this: &Invocation) -> &'static str {
    let request = request_of(&this.rendering_context());
    if request.is_some_and(|request| request.is_xml_compliant()) {
        "/"
    } else {
        ""
    }
}

impl Form {
    /// `setFormActionUri()`.
    fn action_uri(&self, this: &Invocation, view: &ExtbaseView) -> Result<String> {
        if let Some(uri) = optional(this, "actionUri")? {
            return Ok(uri);
        }
        let mut builder = UriBuilder::new(view.extbase.clone(), view.request.clone());
        builder.target_page_type = to_int(&this.argument("pageType"));
        builder.no_cache = this.argument("noCache").to_bool();
        builder.section = string(&this.argument("section"))?;
        builder.create_absolute_uri = this.argument("absolute").to_bool();
        builder.arguments = to_array(&this.argument("additionalParams"));
        builder.add_query_string = this.argument("addQueryString");
        builder.arguments_to_be_excluded_from_query_string =
            strings(&this.argument("argumentsToBeExcludedFromQueryString"))?;
        builder.format = string(&this.argument("format"))?;
        let page_uid = to_int(&this.argument("pageUid"));
        builder.target_page_uid = (page_uid > 0).then_some(page_uid);
        let names = [
            optional(this, "action")?,
            optional(this, "controller")?,
            optional(this, "extensionName")?,
            optional(this, "pluginName")?,
        ];
        let [action, controller, extension, plugin] = &names;
        Ok(builder.uri_for(&ActionTarget {
            action: action.as_deref(),
            controller: controller.as_deref(),
            extension: extension.as_deref(),
            plugin: plugin.as_deref(),
            arguments: to_array(&this.argument("arguments")),
        })?)
    }

    /// `getFieldNamePrefix()`.
    fn field_name_prefix(&self, this: &Invocation, view: &ExtbaseView) -> Result<String> {
        if let Some(prefix) = optional(this, "fieldNamePrefix")? {
            return Ok(prefix);
        }
        if view.extbase.services().request().is_backend() {
            return Ok(String::new());
        }
        let extension = optional(this, "extensionName")?;
        let plugin = optional(this, "pluginName")?;
        Ok(plugin_namespace(
            &view.extbase,
            Some(extension.as_deref().unwrap_or(&view.request.extension_name)),
            Some(plugin.as_deref().unwrap_or(&view.request.plugin_name)),
        )?)
    }

    /// `renderHiddenReferrerFields()`.
    fn referrer_fields(&self, this: &Invocation, view: &ExtbaseView) -> Result<String> {
        let request = &view.request;
        let target: Array = [
            ("@extension", request.extension_name.as_str()),
            ("@controller", request.controller_name.as_str()),
            ("@action", request.action_name.as_str()),
        ]
        .into_iter()
        .collect();
        let mut html = String::from("\n");
        let mut add = |name: &str, value: &str| -> Result<()> {
            html += &hidden_field(this, &format!("__referrer[{name}]"), value)?;
            html += "\n";
            Ok(())
        };
        for (name, value) in target.iter() {
            add(
                &value_to_string(&name.to_value())?,
                &value_to_string(value)?,
            )?;
        }
        let arguments = domain_object::serialize(&request.arguments)?;
        let arguments = typo3_php::base64::base64_encode(&arguments);
        let arguments = String::from_utf8_lossy(&arguments).into_owned();
        add(
            "arguments",
            &append_hmac(&view.extbase, &arguments, HashScope::ReferringArguments),
        )?;
        let target = typo3_php::format::json_encode(&target.into(), 0).unwrap_or_default();
        let target = String::from_utf8_lossy(&target).into_owned();
        add(
            "@request",
            &append_hmac(&view.extbase, &target, HashScope::ReferringRequest),
        )?;
        Ok(html)
    }

    /// `renderRequestTokenHiddenField()`: `action` is the escaped attribute of the tag.
    fn request_token_field(
        &self,
        this: &Invocation,
        view: &ExtbaseView,
        action: &str,
    ) -> Result<String> {
        let token = this.argument("requestToken");
        let mut parameters = Array::new();
        let scope = match &token {
            Value::Int(1) => action.to_owned(),
            Value::String(token) if token.is_empty() => return Ok(String::new()),
            Value::String(token) if token.eq_ignore_ascii_case(b"true") || token == b"@nonce" => {
                action.to_owned()
            }
            Value::String(_) => string(&token)?,
            Value::Object(object) => match object
                .as_any()
                .and_then(|object| object.downcast_ref::<RequestToken>())
            {
                Some(token) => {
                    parameters = token.params.clone();
                    token.scope.clone()
                }
                None => return Ok(String::new()),
            },
            _ => return Ok(String::new()),
        };
        let method = string(&this.argument("method"))?;
        if method.eq_ignore_ascii_case("get") {
            return Err(Exception::new(
                "LogicException",
                "Cannot apply request token for forms sent via HTTP GET",
                1651775963,
            ));
        }
        let signing_type = string(&this.argument("signingType"))?;
        if !matches!(signing_type.as_str(), "" | "0" | "nonce") {
            return Err(Exception::new(
                "LogicException",
                format!("Cannot find request token signing type \"{signing_type}\""),
                1664260307,
            ));
        }
        let mut request = Array::new();
        request.set_at(&["request", "uri"], action);
        let parameters = array_merge_recursive(&parameters, &request);
        let token = view.extbase.services().request_token(&scope, parameters)?;
        let attributes = [
            ("type", "hidden".to_owned()),
            ("name", "__RequestToken".to_owned()),
            ("value", token),
        ];
        Ok(format!(
            "<input {}{}>",
            implode_attributes(&attributes, true),
            ending_slash(this)
        ))
    }
}

impl ViewHelper for Form {
    tag_based!(|this: &Self| match &this.extension {
        Some(extension) => extension.class_name(),
        None => FORM,
    });

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        for name in [
            "action",
            "controller",
            "extensionName",
            "pluginName",
            "section",
            "format",
            "fieldNamePrefix",
            "actionUri",
            "objectName",
            "hiddenFieldClassName",
            "signingType",
            "method",
            "name",
        ] {
            argument(arguments, name, "string")?;
        }
        argument_default(arguments, "arguments", "array", Array::new())?;
        argument(arguments, "pageUid", "int")?;
        argument(arguments, "object", "mixed")?;
        argument_default(arguments, "pageType", "int", 0)?;
        argument_default(arguments, "noCache", "bool", false)?;
        argument_default(arguments, "additionalParams", "array", Array::new())?;
        argument_default(arguments, "absolute", "bool", false)?;
        argument_default(arguments, "addQueryString", "string", false)?;
        argument_default(
            arguments,
            "argumentsToBeExcludedFromQueryString",
            "array",
            Array::new(),
        )?;
        argument(arguments, "requestToken", "mixed")?;
        argument(arguments, "novalidate", "bool")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let view = ExtbaseView::of(this).ok_or_else(|| {
            runtime(
                "ViewHelper f:form can be used only in extbase context and needs a request implementing extbase RequestInterface.",
                1639821904,
            )
        })?;
        let action = self.action_uri(this, &view)?;
        let form_name = this.argument("name");
        {
            let mut tag = self.tag.tag();
            tag.add_attribute("action", &action.as_str().into(), true)?;
            let method = string(&this.argument("method"))?;
            let method = if method.eq_ignore_ascii_case("get") {
                "get"
            } else {
                "post"
            };
            tag.add_attribute("method", &method.into(), true)?;
            if form_name.to_bool() {
                tag.add_attribute("name", &form_name, true)?;
            }
            if matches!(this.argument("novalidate"), Value::Bool(true)) {
                tag.add_attribute("novalidate", &"novalidate".into(), true)?;
            }
        }
        let object_name = match (&self.extension, this.argument("objectName")) {
            (Some(extension), _) => extension.object_name(this)?,
            (None, Value::Null) => form_name,
            (None, name) => name,
        };
        let object = this.argument("object");
        let prefix = self.field_name_prefix(this, &view)?;
        let container = this.rendering_context().view_helper_variable_container();
        if !object_name.is_null() {
            container.add(FORM, "formObjectName", object_name.clone());
        }
        if !object.is_null() {
            container.add(FORM, "formObject", object.clone());
            container.add(FORM, "additionalIdentityProperties", Array::new().into());
        }
        container.add(FORM, "fieldNamePrefix", prefix.as_str().into());
        container.add(FORM, "formFieldNames", Array::new().into());

        let children = value_to_bytes(&this.render_children()?)?;
        let mut content = match optional(this, "hiddenFieldClassName")? {
            Some(class) => format!("\n<div class=\"{}\">", hsc(&class)),
            None => "\n<div>".to_owned(),
        };
        content += &render_hidden_identity_field(this, &object, &string(&object_name)?)?;
        if let Value::Array(identities) = container.get(FORM, "additionalIdentityProperties") {
            for identity in identities.values() {
                content += "\n";
                content += &string(identity)?;
            }
        }
        content += &match &self.extension {
            Some(extension) => extension.hidden_fields(this)?,
            None => self.referrer_fields(this, &view)?,
        };
        content += &self.request_token_field(this, &view, &hsc(&action))?;
        // Every field has been rendered now.
        let names = strings(&container.get(FORM, "formFieldNames"))?;
        let token = trusted_properties::generate_token(
            &view.extbase,
            &names.iter().map(String::as_str).collect::<Vec<_>>(),
            &prefix,
        )?;
        content += &hidden_field(this, "__trustedProperties", &token)?;
        content += "\n</div>\n";
        let mut content = content.into_bytes();
        content.extend(children);
        self.tag.tag().set_content(Some(content));

        for name in ["fieldNamePrefix", "formFieldNames", "renderedHiddenFields"] {
            container.remove(FORM, name);
        }
        if !object.is_null() {
            container.remove(FORM, "formObject");
            container.remove(FORM, "additionalIdentityProperties");
        }
        if !object_name.is_null() {
            container.remove(FORM, "formObjectName");
        }
        container.remove(CHECKBOX, "checkboxFieldNames");
        Ok(self.tag.render())
    }
}

/// `f:form.validationResults`.
#[derive(Default)]
pub struct ValidationResults;

impl ViewHelper for ValidationResults {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\ValidationResultsViewHelper"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        argument_default(arguments, "for", "string", "")?;
        argument_default(arguments, "as", "string", "validationResults")
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let view = ExtbaseView::of(this).ok_or_else(|| {
            runtime(
                "ValidationResultsViewHelper needs an extbase request to work.",
                1724244193,
            )
        })?;
        let results = view.request.original_request_mapping_results.clone();
        let results = results
            .unwrap_or_else(ErrorResult::new)
            .for_property(&string(&this.argument("for"))?);
        let variables: Array = [(string(&this.argument("as"))?, results.to_value())]
            .into_iter()
            .collect();
        let context = this.rendering_context();
        let global = context.variable_provider();
        context.set_variable_provider(Rc::new(ScopedVariableProvider::new(
            global.clone(),
            StandardVariableProvider::from_array(variables),
        )));
        let content = this.render_children();
        context.set_variable_provider(global);
        Ok(Value::String(value_to_bytes(&content?)?))
    }
}
