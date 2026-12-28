//! The host of `foundation.rs`: the test instance of the oracle as a visitor or a backend user
//! sees it.

use std::rc::Rc;

use serde_json::Value as Json;
use typo3_authentication::{BackendUser, GroupData};
use typo3_core::{Environment, Tca};
use typo3_database::Connection;
use typo3_extbase::{Error, Extbase, HostServices, Registry, Result};
use typo3_fluid_typo3::RenderingContextFactory;
use typo3_fluid_typo3::context::{ApplicationType, Request};
use typo3_fluid_typo3::php::json_to_value;
use typo3_fluid_typo3::resource::FalProvider;
use typo3_page::{Context, Globals};
use typo3_php::array::ArrayPath;
use typo3_php::datetime::TimeZone;
use typo3_php::{Array, Value};
use typo3_resource::user::BackendUserData;
use typo3_resource::{Fal, User};

use crate::{base, services};

pub struct FormHost {
    base: Rc<base::Host>,
    request: Request,
    globals: Globals,
    files: Rc<Files>,
}

struct Files {
    connection: Rc<Connection>,
    tca: Rc<Tca>,
    environment: Environment,
    configuration: typo3_resource::Configuration,
    is_frontend: bool,
    user: Option<User>,
}

impl FalProvider for Files {
    fn fal(&self) -> Fal<'_> {
        let mut fal = Fal::new(
            &self.connection,
            &self.tca,
            &self.environment,
            self.configuration.clone(),
            1_700_000_000,
        );
        fal.case_sensitive_file_system = true;
        fal.request = Some(typo3_resource::Request {
            application: match self.is_frontend {
                true => typo3_resource::ApplicationType::Frontend,
                false => typo3_resource::ApplicationType::Backend,
            },
            entry_script_url: "https://example.com/index.php".into(),
            eid: false,
        });
        fal.user = self.user.clone();
        fal
    }
}

/// An empty PHP array is a JSON list.
pub fn array(json: &Json) -> Array {
    match json_to_value(json) {
        Value::Array(array) => array,
        _ => Array::new(),
    }
}

fn text(json: &Json) -> String {
    json.as_str().unwrap_or_default().to_owned()
}

/// `$GLOBALS['BE_USER']` of the recording, `None` for a visitor.
pub fn backend_user(json: &Json) -> Option<BackendUser> {
    let user = json.get("user")?;
    let mut group_data = GroupData::default();
    for (name, list) in json["groupData"].as_object().unwrap() {
        if let Some(list) = list.as_str() {
            group_data.set(name, list.to_owned());
        }
    }
    let groups = json["groups"].as_array().unwrap();
    let groups: Vec<i64> = groups.iter().filter_map(Json::as_i64).collect();
    let main_group = groups.first().copied().unwrap_or(0);
    let workspace = json["workspace"].as_i64().unwrap();
    Some(BackendUser::from_state(
        array(user),
        group_data,
        groups,
        workspace,
        main_group,
        Array::new(),
        Array::new(),
    ))
}

impl FormHost {
    /// The Extbase of a request by the recorded user; `extension` are its Rust classes.
    pub fn extbase(environment: &Json, user: &Json, is_frontend: bool) -> Rc<Extbase> {
        let statements = environment["schema"].as_array().unwrap().iter();
        let statements: Vec<&str> = statements.map(|sql| sql.as_str().unwrap()).collect();
        let connection = services::connection(environment["server"].as_str(), &statements);
        base::insert_rows(&connection, environment);
        let base = base::Host::with_connection(environment, connection);
        for (path, content) in environment["files"].as_object().unwrap() {
            let path = base.directory.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content.as_str().unwrap()).unwrap();
        }
        for storage in ["fileadmin", "hidden"] {
            std::fs::create_dir_all(base.directory.join(storage).join("_processed_")).unwrap();
        }
        let conf_vars = &environment["confVars"];
        let fluid = base.fluid();
        let mut files = Files {
            connection: base.connection(),
            tca: base.tca(),
            environment: fluid.services().environment.clone(),
            configuration: base::file_configuration(conf_vars),
            is_frontend,
            user: None,
        };
        if let Some(record) = user.get("user") {
            let data = BackendUserData {
                uid: record["uid"].as_i64().unwrap(),
                username: text(&record["username"]),
                admin: record["admin"] == 1,
                options: record["options"].as_i64().unwrap(),
                file_mounts: text(&user["groupData"]["filemounts"]),
                file_permissions: text(&user["groupData"]["file_permissions"]),
                ..BackendUserData::default()
            };
            let user = typo3_resource::user::user(&files.fal(), &data).unwrap();
            files.user = Some(user);
        }
        let request = Request {
            application_type: match is_frontend {
                true => ApplicationType::Frontend,
                false => ApplicationType::Backend,
            },
            parsed_body: None,
            ..base.request()
        };
        Extbase::new(
            Registry::new([typo3_form::extension()]),
            Rc::new(Self {
                base,
                request,
                globals: Globals {
                    sim_exec_time: 1_700_000_000,
                    sim_access_time: 1_700_000_000 - 1_700_000_000 % 60,
                    enable_mount_pids: false,
                    hide_pages_if_not_translated_by_default: false,
                },
                files: Rc::new(files),
            }),
        )
    }
}

impl HostServices for FormHost {
    fn connection(&self) -> Rc<Connection> {
        self.base.connection()
    }
    fn tca(&self) -> Rc<Tca> {
        self.base.tca()
    }
    fn context(&self) -> Context {
        self.base.context()
    }
    fn globals(&self) -> Globals {
        self.globals
    }
    fn configuration_variables(&self) -> Array {
        self.base.configuration_variables()
    }
    fn persistence_classes(&self) -> Array {
        Array::new()
    }
    fn typoscript_setup(&self) -> Result<Rc<Array>> {
        Ok(Rc::new(Array::new()))
    }
    fn request(&self) -> Request {
        self.request.clone()
    }
    fn fluid(&self) -> Rc<RenderingContextFactory> {
        self.base.fluid()
    }
    fn files(&self) -> Result<Rc<dyn FalProvider>> {
        Ok(self.files.clone())
    }
    fn now(&self) -> i64 {
        self.base.now()
    }
    fn timezone(&self) -> TimeZone {
        TimeZone::Utc
    }
    /// The recorded overrides only have TEXT objects with a value.
    fn page_content_object(&self, name: &str, configuration: &Array, _: &str) -> Result<String> {
        match (name, configuration.at(&["value"])) {
            ("TEXT", Some(value)) => Ok(value.as_str().unwrap().to_owned()),
            _ => Err(Error::unsupported(name)),
        }
    }
}
