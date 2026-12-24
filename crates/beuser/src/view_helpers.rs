//! `ViewHelpers`, for the templates of both modules.

use std::rc::Rc;

use typo3_extbase::Extension;
use typo3_extbase::domain_object::DomainObject;
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{ArgumentDefinition, Exception, Invocation, TagBased, ViewHelper};
use typo3_fluid_typo3::Services;
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::php::{hsc, json_to_value, to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::class;

type Result<T> = typo3_fluid::Result<T>;

pub(crate) fn register(extension: Extension) -> Extension {
    fn add<V: ViewHelper + 'static>(extension: Extension, create: fn() -> V) -> Extension {
        let class = create().class_name().to_owned();
        extension.view_helper(&class, move || Rc::new(create()) as Rc<dyn ViewHelper>)
    }
    let extension = add(extension, || ArrayElement);
    let extension = add(extension, || IsArray);
    let extension = add(extension, || MfaStatus(TagBased::new("span")));
    let extension = add(extension, || Permissions);
    let extension = add(extension, || SpriteIconForRecord);
    add(extension, || {
        SwitchUser(TagBased::new("typo3-backend-switch-user"))
    })
}

fn required(arguments: &mut ArgumentDefinitions, name: &str, type_: &str) -> Result<()> {
    arguments.register(ArgumentDefinition::new(name, type_, name).required())?;
    Ok(())
}

fn services(this: &Invocation) -> Result<Rc<Services>> {
    Services::of(&this.rendering_context())
}

/// `$GLOBALS['LANG']->sL()` with a label of the extension.
fn label(services: &Services, file: &str, key: &str) -> Result<String> {
    let label = format!("LLL:EXT:beuser/Resources/Private/Language/{file}.xlf:{key}");
    let label = services.backend_language_service().sl(&label);
    label.map_err(|error| typo3_extbase::Error::from(error).into())
}

fn icon(services: &Services, identifier: &str, alternative: Option<&str>) -> Result<String> {
    let icons = &services.icon_factory;
    icons
        .get_icon(identifier, IconSize::Small, None, None)?
        .render(alternative)
}

macro_rules! class_name {
    ($name:literal) => {
        fn class_name(&self) -> &str {
            class!($name)
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    };
}

/// What `AbstractTagBasedViewHelper` does.
macro_rules! tag_based {
    () => {
        fn validate_additional_arguments(
            &self,
            _: &typo3_fluid::node::ViewHelperNode,
            _: &[Key],
        ) -> Result<()> {
            Ok(())
        }

        fn handle_additional_arguments(&self, _: &Invocation, arguments: Array) -> Result<()> {
            self.0.handle_additional_arguments(arguments);
            Ok(())
        }

        fn initialize(&self, this: &Invocation) -> Result<()> {
            self.0.initialize(this)
        }

        fn escape_output(&self) -> bool {
            false
        }
    };
}

/// `beuser:arrayElement`.
struct ArrayElement;

impl ViewHelper for ArrayElement {
    class_name!("ViewHelpers\\ArrayElementViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "array", "array")?;
        required(arguments, "key", "string")?;
        arguments.register(ArgumentDefinition::new("subKey", "string", "subKey").default(""))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let array = this.argument("array");
        let mut result = Value::from("");
        if let Value::Array(array) = &array
            && let Some(value) = array.at(&[&value_to_string(&this.argument("key"))?])
            && !value.is_null()
        {
            let sub_key = value_to_string(&this.argument("subKey"))?;
            let sub_value = match value {
                Value::Array(value) if !matches!(&*sub_key, "" | "0") => value.at(&[&sub_key]),
                _ => None,
            };
            let sub_value = sub_value.filter(|value| !value.is_null());
            result = sub_value.unwrap_or(value).clone();
        }
        match result {
            Value::Null | Value::Array(_) | Value::Object(_) => Err(Exception::new(
                class!("Exception"),
                "Only scalar return values (string, int, float or double) are supported.",
                1382284105,
            )),
            result => Ok(value_to_string(&result)?.into()),
        }
    }
}

/// `beuser:isArray`.
struct IsArray;

impl ViewHelper for IsArray {
    class_name!("ViewHelpers\\IsArrayViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "value", "mixed")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        Ok(matches!(this.argument("value"), Value::Array(_)).into())
    }
}

/// `beuser:mfaStatus`.
struct MfaStatus(TagBased);

/// Whether a user has active MFA providers and whether one of the providers is locked, from the
/// field `mfa`. The providers are those of the core.
fn mfa_state(mfa: &Array) -> (bool, bool) {
    let entry = |provider: &str| mfa.array_at(&[provider]).filter(|entry| !entry.is_empty());
    let is_set = |entry: &Array, name: &str| entry.at(&[name]).is_some_and(Value::to_bool);
    let attempts = |entry: &Array| entry.at(&["attempts"]).map_or(0, to_int);
    let totp = entry("totp");
    let codes = entry("recovery-codes");
    // Recovery codes are only active besides another provider.
    let is_active = totp.is_some_and(|totp| {
        let secret = totp.at(&["secret"]).and_then(Value::as_str);
        is_set(totp, "active") && secret.is_some_and(|secret| !secret.is_empty())
    });
    let is_locked = totp.is_some_and(|totp| attempts(totp) >= 3)
        || codes.is_some_and(|codes| attempts(codes) >= 3 || !is_set(codes, "codes"));
    (is_active, is_locked)
}

impl ViewHelper for MfaStatus {
    class_name!("ViewHelpers\\MfaStatusViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        required(arguments, "userUid", "int")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let uid = to_int(&this.argument("userUid"));
        let connection = services.connection.as_ref();
        let connection = connection.ok_or_else(|| {
            typo3_extbase::Error::unsupported("beuser:mfaStatus without database")
        })?;
        let rows = connection
            .fetch_all(
                "SELECT mfa FROM be_users WHERE uid = :uid AND deleted = 0",
                &[(":uid".into(), typo3_database::Value::Int(uid))],
            )
            .map_err(typo3_extbase::Error::from)?;
        let mfa = rows
            .first()
            .and_then(|row| row.get("mfa"))
            .map(|mfa| mfa.as_string())
            .and_then(|mfa| serde_json::from_str(&mfa).ok())
            .map(|mfa| json_to_value(&mfa));
        let (is_active, is_locked) = match &mfa {
            Some(Value::Array(mfa)) => mfa_state(mfa),
            _ => (false, false),
        };
        if !is_active {
            return Ok("".into());
        }
        let (class, key) = if is_locked {
            ("badge badge-warning", "lockedMfaProviders")
        } else {
            ("badge badge-info", "mfaEnabled")
        };
        self.0.tag().add_attribute("class", &class.into(), true)?;
        let text = hsc(&label(&services, "locallang", key)?);
        self.0.tag().set_content(Some(text.into_bytes()));
        Ok(self.0.render())
    }
}

/// `beuser:permissions`.
struct Permissions;

impl ViewHelper for Permissions {
    class_name!("ViewHelpers\\PermissionsViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "permission", "int")?;
        required(arguments, "scope", "string")?;
        required(arguments, "pageId", "int")
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let permission = this.argument("permission");
        let scope = hsc(&value_to_string(&this.argument("scope"))?);
        let page = hsc(&value_to_string(&this.argument("pageId"))?);
        let permissions = hsc(&value_to_string(&permission)?);
        let mut html = String::new();
        for mask in [1, 16, 2, 4, 8] {
            let (identifier, class, mode) = if to_int(&permission) & mask != 0 {
                ("actions-check", "text-success", "delete")
            } else {
                ("actions-close", "text-danger", "add")
            };
            // Upstream escapes the label twice.
            let label = hsc(&hsc(&label(
                &services,
                "locallang_mod_permission",
                &mask.to_string(),
            )?));
            html += &format!(
                "<button aria-label=\"{label}, {mode}, {scope}\" title=\"{label}\" data-page=\"{page}\" data-permissions=\"{permissions}\" data-who=\"{scope}\" data-bits=\"{mask}\" data-mode=\"{mode}\" class=\"btn btn-default btn-icon btn-borderless change-permission {class}\">{}</button>",
                icon(&services, identifier, Some("inline"))?
            );
        }
        Ok(html.into())
    }
}

/// `beuser:spriteIconForRecord`.
struct SpriteIconForRecord;

impl ViewHelper for SpriteIconForRecord {
    class_name!("ViewHelpers\\SpriteIconForRecordViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "table", "string")?;
        required(arguments, "object", "object")
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let Some(object) = DomainObject::from_value(&this.argument("object")) else {
            return Ok("".into());
        };
        let mut row = Array::new();
        row.insert("uid", object.uid().map_or(Value::Null, Value::Int));
        for (method, column) in [("getIsDisabled", "disable"), ("getHidden", "hidden")] {
            if object.schema().has_method(method) {
                row.insert(column, object.call(method, Vec::new())?);
            }
        }
        let table = value_to_string(&this.argument("table"))?;
        let services = services(this)?;
        let icons = &services.icon_factory;
        let icon = icons.get_icon_for_record(&table, &row, IconSize::Small)?;
        Ok(icon.render(None)?.into())
    }
}

/// `beuser:SwitchUser`.
struct SwitchUser(TagBased);

impl ViewHelper for SwitchUser {
    class_name!("ViewHelpers\\SwitchUserViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        required(arguments, "backendUser", crate::model::BACKEND_USER)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let target = DomainObject::from_value(&this.argument("backendUser"));
        let target = target.ok_or_else(|| {
            typo3_extbase::Error::unsupported("beuser:SwitchUser without a backend user")
        })?;
        let uid = target.uid().unwrap_or(0);
        let current = target.extbase()?.services().backend_user()?;
        let is_disabled = uid == current.user_id().unwrap_or(0)
            || !crate::model::is_active(&target)?
            || !current.is_admin()
            || current
                .original_user_id_when_in_switch_user_mode()
                .is_some();
        let content = if is_disabled {
            icon(&services, "empty-empty", None)?
        } else {
            icon(&services, "actions-system-backend-user-switch", None)?
        };
        let mut tag = self.0.tag();
        if is_disabled {
            tag.set_tag_name("span");
            let class = tag.attribute("class").unwrap_or_default();
            let class = [class, b" disabled"].concat();
            tag.add_attribute("class", &Value::String(class), true)?;
            tag.add_attribute("disabled", &"disabled".into(), true)?;
        } else {
            let title = label(&services, "locallang", "switchBackMode")?;
            tag.add_attribute("title", &title.into(), true)?;
            tag.add_attribute("targetUser", &uid.to_string().into(), true)?;
        }
        tag.set_content(Some(content.into_bytes()));
        tag.force_closing_tag(true);
        drop(tag);
        Ok(self.0.render())
    }
}
