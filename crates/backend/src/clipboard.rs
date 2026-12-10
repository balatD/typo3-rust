//! `Clipboard` of the backend user: the pads in the module data (`clipboard`), the current pad,
//! the elements of a table, the commands (`setCmd()`), the selection URLs of the List module and
//! the data of the clipboard panel (`getClipboardData()`), as far as an empty clipboard needs.

use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::php::{path, to_int, to_string};
use crate::shell::Shell;

/// `Clipboard` after `initializeClipboard()`.
pub(crate) struct Clipboard {
    /// `$this->clipData`.
    pub clip_data: Array,
    /// `$this->current`.
    pub current: String,
    pub number_of_pads: i64,
    /// `$this->lockToNormal`.
    pub lock_to_normal: bool,
    /// `$this->changed`.
    pub changed: bool,
}

impl Clipboard {
    /// `initializeClipboard()`.
    pub fn initialize(shell: &Shell<'_, '_>) -> Result<Self, Error> {
        let ts_config = shell.ts_config()?;
        let save = path(&ts_config, &["options.", "saveClipboard"]).is_some_and(Value::to_bool);
        let stored = {
            let user = shell.scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            user.module_data(
                &shell.scope.auth(),
                "clipboard",
                if save { "" } else { "ses" },
            )
        };
        let mut data = match stored {
            Some(Value::Array(data)) => data,
            _ => Array::new(),
        };
        if data.get(&Key::from("normal")).is_none() {
            data.insert("normal", Array::new());
        }
        let number_of_pads = path(&ts_config, &["options.", "clipboardNumberPads"])
            .map(to_int)
            .unwrap_or(3)
            .clamp(0, 20);
        let mut clip_data = Array::new();
        clip_data.insert(
            "normal",
            match data.get(&Key::from("normal")) {
                Some(Value::Array(normal)) => Value::Array(normal.clone()),
                _ => Value::Array(Array::new()),
            },
        );
        for pad in 1..=number_of_pads {
            let index = format!("tab_{pad}");
            let value = match data.get(&Key::from(index.as_str())) {
                Some(Value::Array(pad)) => Value::Array(pad.clone()),
                _ => Value::Array(Array::new()),
            };
            clip_data.insert(index.as_str(), value);
        }
        let current = data
            .get(&Key::from("current"))
            .map(to_string)
            .unwrap_or_default();
        let current = if clip_data.get(&Key::from(current.as_str())).is_some() {
            current
        } else {
            "normal".to_string()
        };
        clip_data.insert("current", current.as_str());
        Ok(Self {
            clip_data,
            current,
            number_of_pads,
            lock_to_normal: false,
            changed: false,
        })
    }

    /// `hasElements()`.
    pub fn has_elements(&self) -> bool {
        self.clip_data.values().any(|pad| match pad {
            Value::Array(pad) => matches!(pad.get(&Key::from("el")), Some(Value::Array(elements)) if !elements.is_empty()),
            _ => false,
        })
    }

    /// `elFromTable($table)` of the current pad: references with their values.
    pub fn el_from_table(&self, table: &str) -> Vec<(String, Value)> {
        let Some(Value::Array(pad)) = self.clip_data.get(&Key::from(self.current.as_str())) else {
            return Vec::new();
        };
        let Some(Value::Array(elements)) = pad.get(&Key::from("el")) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (reference, value) in elements.iter() {
            if !value.to_bool() {
                continue;
            }
            let reference = match reference {
                Key::String(s) => String::from_utf8_lossy(s).into_owned(),
                Key::Int(i) => i.to_string(),
            };
            let element_table = reference.split('|').next().unwrap_or_default();
            if table.is_empty() || element_table == table {
                out.push((reference.clone(), value.clone()));
            }
        }
        out
    }

    fn pad(&self, identifier: &str) -> Option<&Array> {
        match self.clip_data.get(&Key::from(identifier)) {
            Some(Value::Array(pad)) => Some(pad),
            _ => None,
        }
    }

    /// `$this->clipData[$pad][$name] = $value`.
    fn set_pad_entry(&mut self, identifier: &str, name: &str, value: Value) {
        let mut pad = self.pad(identifier).cloned().unwrap_or_default();
        pad.insert(name, value);
        self.clip_data.insert(identifier, Value::Array(pad));
    }

    /// `isElements()`.
    fn is_elements(&self) -> bool {
        matches!(
            self.pad(&self.current).and_then(|pad| pad.get(&Key::from("el"))),
            Some(Value::Array(elements)) if !elements.is_empty()
        )
    }

    /// `setCmd()`: commands with elements are not supported.
    pub fn set_cmd(&mut self, command: &Array) -> Result<(), Error> {
        if matches!(command.get(&Key::from("el")), Some(Value::Array(elements)) if !elements.is_empty())
        {
            return Err(Error::unsupported("selecting clipboard elements"));
        }
        if let Some(pad) = command
            .get(&Key::from("setP"))
            .filter(|pad| pad.to_bool())
            .map(to_string)
        {
            self.set_current_pad(&pad);
        }
        if command
            .get(&Key::from("remove"))
            .is_some_and(Value::to_bool)
        {
            return Err(Error::unsupported("removing clipboard elements"));
        }
        if let Some(pad) = command
            .get(&Key::from("removeAll"))
            .filter(|pad| pad.to_bool())
            .map(to_string)
        {
            self.clip_data.insert(pad.as_str(), Array::new());
            self.changed = true;
        }
        if let Some(mode) = command
            .get(&Key::from("setCopyMode"))
            .filter(|mode| !mode.is_null())
        {
            let mode = if mode.to_bool() { "copy" } else { "" };
            let current = self.current.clone();
            self.set_pad_entry(&current, "mode", Value::from(mode));
            self.changed = true;
        }
        Ok(())
    }

    /// `setCurrentPad()`.
    pub fn set_current_pad(&mut self, identifier: &str) {
        if !self.lock_to_normal && self.current != identifier {
            if self.clip_data.get(&Key::from(identifier)).is_some() {
                self.current = identifier.to_string();
                self.clip_data.insert("current", identifier);
            }
            if self.current != "normal" || !self.is_elements() {
                let current = self.current.clone();
                self.set_pad_entry(&current, "mode", Value::from(""));
            }
            self.changed = true;
        }
    }

    /// `cleanCurrent()`: elements of the current pad would need an access check.
    pub fn clean_current(&mut self) -> Result<(), Error> {
        if matches!(
            self.pad(&self.current).and_then(|pad| pad.get(&Key::from("el"))),
            Some(Value::Array(elements)) if !elements.is_empty()
        ) {
            return Err(Error::unsupported("clipboard elements"));
        }
        Ok(())
    }

    /// `endClipboard()`: saves a changed clipboard to the module data.
    pub fn end_clipboard(&mut self, shell: &Shell<'_, '_>) -> Result<(), Error> {
        if self.changed {
            let scope = shell.scope;
            let ctx = scope.auth();
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            user.push_module_data(
                &ctx,
                "clipboard",
                Value::Array(self.clip_data.clone()),
                false,
            )?;
        }
        self.changed = false;
        Ok(())
    }

    /// `removeElement()`: removes an element of the current pad.
    pub fn remove_element(&mut self, key: &str) {
        let current = self.current.clone();
        if let Some(Value::Array(mut elements)) = self
            .pad(&current)
            .and_then(|pad| pad.get(&Key::from("el")))
            .cloned()
        {
            elements.remove(&Key::from(key));
            self.set_pad_entry(&current, "el", Value::Array(elements));
        }
        self.changed = true;
    }

    /// `currentMode()`.
    pub fn current_mode(&self) -> &'static str {
        match self
            .pad(&self.current)
            .and_then(|pad| pad.get(&Key::from("mode")))
            .map(to_string)
        {
            Some(mode) if mode == "copy" => "copy",
            _ => "cut",
        }
    }

    /// `isSelected($table, $uid)`: the mode of a selected record, empty otherwise.
    pub fn is_selected(&self, table: &str, uid: i64) -> String {
        let key = format!("{table}|{uid}");
        let selected = self
            .pad(&self.current)
            .and_then(|pad| match pad.get(&Key::from("el")) {
                Some(Value::Array(elements)) => elements.get(&Key::from(key.as_str())).cloned(),
                _ => None,
            })
            .is_some_and(|value| value.to_bool());
        if !selected {
            return String::new();
        }
        if self.current == "normal" {
            self.current_mode().to_string()
        } else {
            "any".to_string()
        }
    }

    /// `selUrlDB()`: the URL of the current route selecting (or deselecting) a record.
    pub fn sel_url_db(
        &self,
        shell: &Shell<'_, '_>,
        table: &str,
        uid: i64,
        copy: bool,
        deselect: bool,
    ) -> Result<String, Error> {
        let mut elements = Array::new();
        elements.insert(
            format!("{table}|{uid}").as_str(),
            if deselect { 0 } else { 1 },
        );
        let command: Array = [
            ("el", Value::Array(elements)),
            ("setCopyMode", Value::Int(i64::from(copy))),
        ]
        .into_iter()
        .collect();
        let mut parameters = shell.request.query.clone();
        parameters.insert("CB", Value::Array(command));
        let route = shell
            .request
            .route
            .as_ref()
            .map(|result| result.route.identifier.clone())
            .unwrap_or_default();
        shell.uri(&route, &parameters)
    }

    /// `getClipboardData($table)` of a clipboard without elements.
    pub fn clipboard_data(&self, shell: &Shell<'_, '_>, table: &str) -> Result<Array, Error> {
        if self.has_elements() {
            return Err(Error::unsupported("the clipboard panel with elements"));
        }
        let core = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
        let tab = |identifier: String, title: String, description: String| -> Value {
            Value::Array(
                [
                    ("identifier", Value::from(identifier)),
                    ("info", Value::from("")),
                    ("title", Value::from(title)),
                    ("description", Value::from(description)),
                    ("items", Value::Array(Array::new())),
                ]
                .into_iter()
                .collect(),
            )
        };
        let mut tabs = Array::new();
        tabs.push(tab(
            "normal".into(),
            shell.sl(&format!("{core}labels.normal"))?,
            shell.sl(&format!("{core}labels.normal-description"))?,
        ));
        for pad in 1..=self.number_of_pads {
            tabs.push(tab(
                format!("tab_{pad}"),
                typo3_backend_utility::php::sprintf(
                    &shell.sl(&format!("{core}labels.cliptabs-name"))?,
                    &[&pad.to_string()],
                ),
                shell.sl(&format!("{core}labels.cliptabs-description"))?,
            ));
        }
        Ok([
            ("current", Value::from(self.current.as_str())),
            ("copyMode", Value::from(self.current_mode())),
            (
                "elementCount",
                Value::Int(self.el_from_table(table).len() as i64),
            ),
            ("tabs", Value::Array(tabs)),
        ]
        .into_iter()
        .collect())
    }
}

/// `ClipboardController::processRequest()`.
pub(crate) fn process_request(
    scope: &crate::application::Scope<'_>,
    request: &crate::application::BackendRequest,
) -> Result<typo3_frontend::Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut clipboard = Clipboard::initialize(&shell)?;
    if let Some(Value::Array(command)) = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("CB")))
        && !command.is_empty()
    {
        clipboard.set_cmd(command)?;
    }
    clipboard.clean_current()?;
    clipboard.end_clipboard(&shell)?;
    let action = request
        .query
        .get(&Key::from("action"))
        .map(to_string)
        .unwrap_or_default();
    let data = if action == "getClipboardData" {
        let table = request
            .body
            .as_ref()
            .and_then(|body| body.get(&Key::from("table")))
            .map(to_string)
            .unwrap_or_default();
        let mut data = clipboard.clipboard_data(&shell, &table)?;
        let core = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
        let misc = "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:";
        let mut labels = Array::new();
        for (name, label) in [
            ("clipboard", format!("{core}buttons.clipboard")),
            ("copyElements", format!("{misc}copyElements")),
            ("moveElements", format!("{misc}moveElements")),
            ("copy", format!("{core}cm.copy")),
            ("cut", format!("{core}cm.cut")),
            ("info", format!("{core}cm.info")),
            ("removeAll", format!("{core}buttons.removeAll")),
            ("removeItem", format!("{core}labels.removeItem")),
            ("element", format!("{core}labels.clipboardElement")),
            ("control", format!("{core}labels._CONTROL_")),
        ] {
            labels.insert(name, shell.sl(&label)?);
        }
        data.insert("labels", Value::Array(labels));
        // `count($clipboardData)` includes the labels
        let success = !data.is_empty();
        [
            ("success", Value::Bool(success)),
            ("data", Value::Array(data)),
        ]
        .into_iter()
        .collect::<Array>()
    } else {
        [
            ("success", Value::Bool(true)),
            ("data", Value::Array(Array::new())),
        ]
        .into_iter()
        .collect::<Array>()
    };
    let mut response = typo3_frontend::Response::new(200);
    response.headers.set(
        "Content-Type",
        vec!["application/json; charset=utf-8".into()],
    );
    response.body = crate::shell::json(&Value::Array(data), 0);
    Ok(response)
}
