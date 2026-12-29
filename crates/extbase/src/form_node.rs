//! The nodes of FormEngine (`NodeInterface`) that extensions bring: elements, containers, field
//! information and field wizards.

use std::rc::Rc;

use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::{Array, Value};

use crate::mvc::ModuleHost;
use crate::{Extbase, Result};

/// `render()` of a node.
pub type FormNode = Rc<dyn Fn(&FormNodeContext) -> Result<NodeResult>>;

/// `render()` of a field control, `None` for an empty array: the field has no such button.
pub type FieldControlNode = Rc<dyn Fn(&FormNodeContext) -> Result<Option<FieldControl>>>;

/// `addData()` of a form data provider, which changes the result array.
pub type FormDataProvider = Rc<dyn Fn(&Rc<Extbase>, &mut Array) -> Result<()>>;

/// The function of a display condition ("USER:"): whether the field is shown, for the record and the
/// arguments behind the function.
pub type DisplayCondition = Rc<dyn Fn(&Rc<Extbase>, &Array, &[String]) -> Result<bool>>;

/// A button next to a field.
#[derive(Debug, Clone, Default)]
pub struct FieldControl {
    pub icon_identifier: String,
    /// A label or its key.
    pub title: String,
    pub link_attributes: Vec<(String, String)>,
    pub java_script_modules: Vec<JavaScriptModuleInstruction>,
}

/// The result array of a node (`initializeResultArray()`); the default is also the empty array some
/// nodes return.
#[derive(Debug, Clone, Default)]
pub struct NodeResult {
    pub html: String,
    pub stylesheet_files: Vec<String>,
    pub java_script_modules: Vec<JavaScriptModuleInstruction>,
    pub inline_language_label_files: Vec<String>,
    pub inline_data: Array,
}

impl NodeResult {
    /// `mergeChildReturnIntoExistingResult()`.
    pub fn merge(&mut self, child: NodeResult, merge_html: bool) {
        if merge_html && !child.html.is_empty() && child.html != "0" {
            self.html.push('\n');
            self.html.push_str(&child.html);
        }
        self.stylesheet_files.extend(child.stylesheet_files);
        self.java_script_modules.extend(child.java_script_modules);
        self.inline_language_label_files
            .extend(child.inline_language_label_files);
        if !child.inline_data.is_empty() {
            typo3_page_renderer::util::merge_recursive_with_overrule(
                &mut self.inline_data,
                &child.inline_data,
            );
        }
    }

    pub fn module(&mut self, instruction: JavaScriptModuleInstruction) {
        self.java_script_modules.push(instruction);
    }
}

/// What FormEngine does for the nodes of extensions.
pub trait FormHost {
    /// `NodeFactory::create($data)->render()`.
    fn render(&self, data: &Array) -> Result<NodeResult>;

    /// `renderFieldInformation()`, `renderFieldControl()` and `renderFieldWizard()` by the name of the
    /// expansion, with the defaults of the element.
    fn expansion(&self, data: &Array, kind: &str, defaults: Array) -> Result<NodeResult>;

    /// `renderLabel()`.
    fn label(&self, data: &Array, for_id: &str) -> Result<String>;

    /// `wrapWithFieldsetAndLegend()` of elements.
    fn fieldset(&self, data: &Array, inner_html: &str) -> Result<String>;

    /// `FormEngineUtility::getIconHtml()` with the same alternative text and title.
    fn icon_html(&self, icon: &str, title: &str) -> Result<String>;

    /// `StringUtility::getUniqueId()`.
    fn unique_id(&self, prefix: &str) -> String;

    /// `DateTimeFactory::createFromTimestamp()`: the value of a date element.
    fn date(&self, timestamp: i64) -> Result<Value>;
}

/// What a node gets.
pub struct FormNodeContext<'c> {
    /// `$this->data`: the result of all data providers with the options of the parent nodes.
    /// Dates of `databaseRow` are objects, see [`FormNodeContext::timestamp`].
    pub data: &'c Array,
    pub extbase: &'c Rc<Extbase>,
    pub host: &'c dyn ModuleHost,
    pub form: &'c dyn FormHost,
}

impl FormNodeContext<'_> {
    /// `renderFieldInformation()` merged into the result, its HTML returned.
    pub fn field_information(&self, defaults: Array, result: &mut NodeResult) -> Result<String> {
        self.expansion("fieldInformation", defaults, result)
    }

    /// `renderFieldControl()` merged into the result, its HTML returned.
    pub fn field_control(&self, defaults: Array, result: &mut NodeResult) -> Result<String> {
        self.expansion("fieldControl", defaults, result)
    }

    /// `renderFieldWizard()` merged into the result, its HTML returned.
    pub fn field_wizard(&self, defaults: Array, result: &mut NodeResult) -> Result<String> {
        self.expansion("fieldWizard", defaults, result)
    }

    fn expansion(&self, kind: &str, defaults: Array, result: &mut NodeResult) -> Result<String> {
        let mut expansion = self.form.expansion(self.data, kind, defaults)?;
        let html = std::mem::take(&mut expansion.html);
        result.merge(expansion, false);
        Ok(html)
    }

    /// `renderLabel()`.
    pub fn label(&self, for_id: &str) -> Result<String> {
        self.form.label(self.data, for_id)
    }

    /// `wrapWithFieldsetAndLegend()` of elements.
    pub fn fieldset(&self, inner_html: &str) -> Result<String> {
        self.form.fieldset(self.data, inner_html)
    }

    /// `getTimestamp()` of a date in `databaseRow`, `None` for `null`.
    pub fn timestamp(value: &Value) -> Option<i64> {
        match value {
            Value::Object(date) => match date.call_method("getTimestamp", Vec::new()) {
                Ok(Value::Int(timestamp)) => Some(timestamp),
                _ => None,
            },
            _ => None,
        }
    }
}

/// `AbstractFormElement::formMaxWidth()`.
pub fn form_max_width(size: i64) -> i64 {
    let compensated = (size as f64 * 1.33).round();
    (compensated * 12.0).ceil() as i64
}
