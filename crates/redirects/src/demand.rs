//! `Demand`: what the modules and the cleanup look for.

use typo3_authentication::php::{to_int, to_string};
use typo3_extbase::mvc::RouteContext;
use typo3_extbase::{Error, Result};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

/// `CREATOR_NOT_FOUND`: redirects of users that do not exist any longer.
pub const CREATOR_NOT_FOUND: i64 = -2;
/// The value of the filters that accept everything.
const ALL: i64 = -1;
const LIMIT: i64 = 50;

pub const DEFAULT_TYPE: &str = "default";
pub const QR_CODE_TYPE: &str = "qrcode";
pub const SHORT_URL_TYPE: &str = "short_url";

const ORDER_FIELDS: [&str; 6] = [
    "source_host",
    "source_path",
    "lasthiton",
    "hitcount",
    "protected",
    "createdon",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Demand {
    pub page: i64,
    pub order_field: String,
    pub is_descending: bool,
    pub redirect_type: String,
    pub source_hosts: Vec<String>,
    pub source_path: String,
    pub target: String,
    pub status_codes: Vec<i64>,
    /// Redirects with fewer hits, 0 for all.
    pub max_hits: i64,
    /// Redirects created before this time.
    pub older_than: Option<i64>,
    /// `None` for all of these.
    pub creation_type: Option<i64>,
    pub protected: Option<i64>,
    pub integrity_status: String,
    pub created_by: Option<i64>,
}

impl Default for Demand {
    fn default() -> Self {
        Self {
            page: 1,
            order_field: "source_host".into(),
            is_descending: false,
            redirect_type: DEFAULT_TYPE.into(),
            source_hosts: Vec::new(),
            source_path: String::new(),
            target: String::new(),
            status_codes: Vec::new(),
            max_hits: 0,
            older_than: None,
            creation_type: None,
            protected: None,
            integrity_status: String::new(),
            created_by: None,
        }
    }
}

/// A `string` parameter under strict types.
fn text(value: Option<&Value>, name: &str, default: &str) -> Result<String> {
    match value {
        None | Some(Value::Null) => Ok(default.to_string()),
        Some(Value::Array(_)) => Err(Error::new(
            typo3_php::Error::TYPE_ERROR,
            0,
            format!("the {name} of the filter is an array"),
        )),
        Some(value) => Ok(to_string(value)),
    }
}

impl Demand {
    /// `fromRequest()`.
    pub fn from_request(context: &RouteContext) -> Result<Self> {
        let request = &context.request;
        let body = request.parsed_body.clone().unwrap_or_default();
        let parameter = |name: &str| {
            let of_query = request
                .query_params
                .at(&[name])
                .filter(|value| !value.is_null());
            of_query.or_else(|| body.at(&[name])).cloned()
        };
        let order_field = text(
            parameter("orderField").as_ref(),
            "orderField",
            "source_host",
        )?;
        let direction = text(
            parameter("orderDirection").as_ref(),
            "orderDirection",
            "asc",
        )?;
        let module_data = context.host.module_data().borrow();
        let redirect_type = module_data.at(&["redirectType"]).map(to_string);
        let mut demand = Self {
            page: parameter("page").as_ref().map_or(1, to_int),
            is_descending: direction == "desc",
            redirect_type: redirect_type.unwrap_or(DEFAULT_TYPE.into()),
            ..Self::default()
        };
        if ORDER_FIELDS.contains(&order_field.as_str()) {
            demand.order_field = order_field;
        }
        let Some(Value::Array(filter)) = parameter("demand") else {
            return Ok(demand);
        };
        let number = |name: &str| filter.at(&[name]).filter(|value| !value.is_null());
        let choice = |name: &str| number(name).map(to_int).filter(|value| *value != ALL);
        demand.source_hosts = match text(filter.at(&["source_host"]), "source_host", "")?.as_str() {
            "" | "0" => Vec::new(),
            host => vec![host.to_string()],
        };
        demand.source_path = text(filter.at(&["source_path"]), "source_path", "")?;
        demand.target = text(filter.at(&["target"]), "target", "")?;
        let status_code = number("target_statuscode").map_or(0, to_int);
        demand
            .status_codes
            .extend(Some(status_code).filter(|code| *code > 0));
        demand.max_hits = number("max_hits").map_or(0, to_int);
        demand.creation_type = choice("creation_type");
        demand.protected = choice("protected");
        demand.integrity_status = number("integrity_status")
            .map(to_string)
            .unwrap_or_default();
        demand.created_by = choice("createdby");
        Ok(demand)
    }

    pub fn limit(&self) -> i64 {
        LIMIT
    }

    pub fn offset(&self) -> i64 {
        self.page.saturating_sub(1).saturating_mul(LIMIT)
    }

    fn direction(is_descending: bool) -> &'static str {
        match is_descending {
            true => "desc",
            false => "asc",
        }
    }

    pub fn order_direction(&self) -> &'static str {
        Self::direction(self.is_descending)
    }

    /// `getParameters()`: the filter for an address.
    pub fn parameters(&self) -> Array {
        let mut parameters = Array::new();
        let mut add = |name: &str, value: Option<Value>| {
            if let Some(value) = value {
                parameters.insert(name, value);
            }
        };
        let text = |text: &String| (!text.is_empty()).then(|| Value::from(text.as_str()));
        let is_type_set = !matches!(self.redirect_type.as_str(), "" | "0");
        add("source_path", text(&self.source_path));
        add("source_host", self.source_hosts.first().and_then(text));
        add(
            "redirect_type",
            text(&self.redirect_type).filter(|_| is_type_set),
        );
        add("target", text(&self.target));
        add(
            "target_statuscode",
            self.status_codes.first().map(|code| Value::Int(*code)),
        );
        add(
            "max_hits",
            (self.max_hits > 0).then_some(Value::Int(self.max_hits)),
        );
        add("creation_type", self.creation_type.map(Value::Int));
        add("protected", self.protected.map(Value::Int));
        add("integrity_status", text(&self.integrity_status));
        add("createdby", self.created_by.map(Value::Int));
        parameters
    }

    /// What the templates read of the demand.
    pub fn view(&self) -> Array {
        let parameters = self.parameters();
        let filters =
            parameters.len() - usize::from(parameters.contains_key(&"redirect_type".into()));
        let mut view = Array::new();
        view.insert("constraints", filters > 0);
        view.insert("parameters", parameters);
        view.insert("page", self.page);
        view.insert("orderField", self.order_field.as_str());
        view.insert("orderDirection", self.order_direction());
        view.insert("defaultOrderDirection", "asc");
        view.insert(
            "reverseOrderDirection",
            Self::direction(!self.is_descending),
        );
        view.insert(
            "firstSourceHost",
            self.source_hosts.first().map_or("", String::as_str),
        );
        view.insert(
            "firstStatusCode",
            self.status_codes.first().map_or(0, |code| *code),
        );
        view.insert("sourcePath", self.source_path.as_str());
        view.insert("target", self.target.as_str());
        view.insert("maxHits", self.max_hits);
        view.insert("creationType", self.creation_type.unwrap_or(ALL));
        view.insert("protected", self.protected.unwrap_or(ALL));
        view.insert(
            "integrityStatus",
            Some(self.integrity_status.as_str())
                .filter(|status| !status.is_empty())
                .map_or(Value::Null, Value::from),
        );
        view.insert("createdBy", self.created_by.unwrap_or(ALL));
        view
    }
}
