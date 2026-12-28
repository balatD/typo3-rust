//! `formvh:form.uploadedResource` and `formvh:form.uploadDeleteCheckbox`.

use typo3_extbase::persistence::ObjectStorage;
use typo3_extbase::view_helpers::{Field, field_with_errors, register_field_name, tag_based};
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Invocation, Result, TagBased, ViewHelper};
use typo3_fluid_typo3::php::{hsc, to_int, value_to_bytes, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::format::json_encode;
use typo3_php::{Array, Value};

use super::{argument, form_runtime, required, with_default};
use crate::class;
use crate::signature::{Scope, sign};
use crate::upload::{files_of, reference};

pub(super) struct UploadedResource {
    tag: TagBased,
}

impl Default for UploadedResource {
    fn default() -> Self {
        Self {
            tag: TagBased::new("input"),
        }
    }
}

impl ViewHelper for UploadedResource {
    tag_based!(|_: &Self| class!("ViewHelpers\\Form\\UploadedResourceViewHelper"));

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_with_errors(arguments)?;
        argument(arguments, "as", "string")?;
        with_default(arguments, "accept", "array", Array::new())?;
        with_default(arguments, "multiple", "boolean", false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let field = Field {
            this,
            tag: &self.tag,
        };
        let extbase = form_runtime(this)?.extbase().clone();
        let name = field.name()?;
        let is_multiple = this.argument("multiple").to_bool();
        // A file with an error is not offered again.
        let mut resource = match field.mapping_results()?.has_errors() {
            true => Value::Null,
            false => field.value(false)?,
        };
        let files = files_of(&resource)?;
        let is_storage = ObjectStorage::from_value(&resource).is_some();
        if is_multiple && !is_storage && !files.is_empty() {
            let storage = ObjectStorage::new();
            storage.attach(&resource, Value::Null)?;
            resource = storage.to_value();
        } else if !is_storage && files.is_empty() {
            resource = Value::Null;
        }
        if let Value::Array(accept) = this.argument("accept")
            && !accept.is_empty()
        {
            let types = accept.values().map(value_to_string);
            field.attribute("accept", types.collect::<Result<Vec<_>>>()?.join(","))?;
        }
        let id = self.tag.additional_arguments().at(&["id"]).cloned();
        let id = id.filter(|id| !id.is_null());
        let id = id.map(|id| value_to_string(&id)).transpose()?;
        let mut html = Vec::new();
        if !resource.is_null() {
            for (index, file) in files.iter().filter_map(reference).enumerate() {
                let suffix = if is_storage || is_multiple {
                    format!("-{index}")
                } else {
                    String::new()
                };
                let id = id
                    .as_ref()
                    .map(|id| format!(" id=\"{}-file-reference{suffix}\"", hsc(id)));
                let pointer = sign(&extbase, &file.pointer(), Scope::ResourcePointer)?;
                html.extend(
                    format!(
                        "<input type=\"hidden\" name=\"{}[__submittedFiles][{index}][submittedFile][resourcePointer]\" value=\"{}\"{} />",
                        hsc(&name),
                        hsc(&pointer),
                        id.unwrap_or_default()
                    )
                    .into_bytes(),
                );
            }
            let variable = value_to_bytes(&this.argument("as"))?;
            let variables = this.rendering_context().variable_provider();
            variables.add(&variable, resource)?;
            html.extend(value_to_bytes(&this.render_children()?)?);
            variables.remove(&variable);
        }
        for part in ["name", "type", "tmp_name", "error", "size"] {
            register_field_name(this, &format!("{name}[{part}]"));
        }
        field.attribute("type", "file")?;
        if is_multiple {
            field.attribute("name", format!("{name}[]"))?;
            field.attribute("multiple", true)?;
        } else {
            field.attribute("name", name)?;
        }
        field.set_error_class()?;
        html.extend(self.tag.tag().render());
        Ok(Value::String(html))
    }
}

pub(super) struct UploadDeleteCheckbox {
    tag: TagBased,
}

impl Default for UploadDeleteCheckbox {
    fn default() -> Self {
        Self {
            tag: TagBased::new("input"),
        }
    }
}

impl ViewHelper for UploadDeleteCheckbox {
    tag_based!(|_: &Self| class!("ViewHelpers\\Form\\UploadDeleteCheckboxViewHelper"));

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_with_errors(arguments)?;
        let file_reference = typo3_extbase::domain::FILE_REFERENCE;
        required(arguments, "fileReference", file_reference)?;
        with_default(arguments, "fileIndex", "int", 0)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let field = Field {
            this,
            tag: &self.tag,
        };
        let file = this.argument("fileReference");
        let Some(file) = reference(&file) else {
            return Ok("".into());
        };
        let index = to_int(&this.argument("fileIndex"));
        let data: [(&str, Value); 3] = [
            ("property", this.argument("property")),
            ("fileIndex", index.into()),
            ("fileUid", file.uid_local().into()),
        ];
        let data: Array = data.into_iter().collect();
        let data = json_encode(&data.into(), 0).unwrap_or_default();
        let data = String::from_utf8_lossy(&data).into_owned();
        let extbase = form_runtime(this)?.extbase().clone();
        field.attribute("type", "checkbox")?;
        field.attribute("name", format!("{}[__deleteFile][{index}]", field.name()?))?;
        field.attribute("value", sign(&extbase, &data, Scope::DeleteFile)?)?;
        let index = index.to_string();
        let is_checked = match field.value(false)? {
            Value::Array(value) => value
                .at(&["__deleteFile", &index])
                .is_some_and(Value::to_bool),
            _ => false,
        };
        if is_checked {
            field.attribute("checked", "checked")?;
        }
        Ok(Value::String(self.tag.tag().render()))
    }
}
