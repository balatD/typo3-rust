//! The fixture extension `extbase_upload` of `sysext/extbase`, declared in Rust.

use typo3_extbase::domain::FILE_REFERENCE;
use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, Response};
use typo3_extbase::persistence::{ObjectStorage, RepositoryDefinition};
use typo3_extbase::reflection::{
    Authorize, ClassSchema, FileUpload, Method, Parameter, Property, RateLimit, Type,
};
use typo3_extbase::{Extension, Result};
use typo3_php::{Array, Value};
use typo3_resource::DuplicationBehavior;

pub const SINGLE_FILE: &str = "TYPO3Tests\\ExtbaseUpload\\Domain\\Model\\Singlefile";
pub const REPOSITORY: &str =
    "TYPO3Tests\\ExtbaseUpload\\Domain\\Repository\\SinglefileRepository";

fn options<V: Into<Value>>(entries: impl IntoIterator<Item = (&'static str, V)>) -> Array {
    entries.into_iter().map(|(k, v)| (k, v.into())).collect()
}

fn mime_types(types: &[&str]) -> Value {
    let types: Array = types.iter().copied().collect();
    options([("allowedMimeTypes", types)]).into()
}

pub fn extbase_upload() -> Extension {
    let extensions: Array = ["exe"].into_iter().collect();
    let app_types = [
        "application/pdf",
        "application/x-dosexec",
        "application/x-msdos-program",
        "application/x-dosexec",
        "application/x-msdownload",
        "application/x-mz-executable",
        "application/x-wine-extension-mz",
        "application/x-executable",
        "application/binary",
        "application/x-ms-application",
        "application/dos-exe",
        "application/x-ms-dos-executable",
        "application/vnd.microsoft.portable-executable",
        "application/x-winexe",
    ];
    let rules = [
        ("fileUnrestricted", Array::new(), Array::new()),
        (
            "fileImage",
            options([("mimeType", mime_types(&["image/jpeg"]))]),
            options([("mimeType", mime_types(&["image/jpeg"]))]),
        ),
        (
            "fileApp",
            options([("mimeType", mime_types(&app_types))]),
            options([(
                "mimeType",
                mime_types(&["application/x-dosexec", "application/x-msdos-program"]),
            )]),
        ),
    ];
    let mut rules = rules.to_vec();
    for (name, extension) in [
        (
            "fileExtension",
            options([("allowedFileExtensions", extensions.clone())]),
        ),
        (
            "fileExtensionstorage",
            options([("useStorageDefaults", true)]),
        ),
        (
            "fileExtensionstorageplus",
            options([
                ("allowedFileExtensions", Value::from(extensions)),
                ("useStorageDefaults", true.into()),
            ]),
        ),
    ] {
        let rule = options([("fileExtension", extension)]);
        rules.push((name, rule.clone(), rule));
    }
    let uploads = |validation: Array| FileUpload {
        add_random_suffix: false,
        duplication_behavior: DuplicationBehavior::Replace,
        upload_folder: "1:/user_upload/".into(),
        ..FileUpload::new(validation)
    };
    let mut schema = ClassSchema::entity(SINGLE_FILE)
        .property(Property::new("title", Type::string().nullable()).default(Value::Null))
        .accessors("title");
    for (name, mut single, _) in rules.clone() {
        if single.is_empty() {
            single.insert("maxFiles", 1);
        }
        let property = format!("{name}Single");
        schema = schema
            .property(
                Property::new(&property, Type::object(FILE_REFERENCE).nullable())
                    .default(Value::Null)
                    .file_upload(uploads(single)),
            )
            .accessors(&property);
    }
    let mut multiple = Vec::new();
    for (name, _, mut multi) in rules {
        multi.insert("maxFiles", 10);
        let property = format!("{name}Multi");
        schema = schema
            .property(
                Property::new(&property, Type::object_storage(FILE_REFERENCE))
                    .file_upload(uploads(multi)),
            )
            .accessors(&property);
        multiple.push(property);
    }
    let schema = ["__construct", "initializeObject"]
        .into_iter()
        .fold(schema, |schema, name| {
            let multiple = multiple.clone();
            schema.method(Method::new(name, move |object, _| {
                for property in &multiple {
                    object.write(property, ObjectStorage::new().to_value())?;
                }
                Ok(Value::Null)
            }))
        });
    Extension::new("extbase_upload")
        .class(schema)
        .repository(
            RepositoryDefinition::new(REPOSITORY)
                .query_settings(|settings| settings.respect_storage_page = false),
        )
        .controller(SingleFileUploadController)
}

struct SingleFileUploadController;

impl Controller for SingleFileUploadController {
    fn schema(&self) -> ClassSchema {
        let item = || Parameter::new("item", Type::object(SINGLE_FILE));
        ClassSchema::controller("TYPO3Tests\\ExtbaseUpload\\Controller\\SingleFileUploadController")
            .method(Method::action("listAction"))
            .method(Method::action("newAction"))
            .method(Method::action("createAction").parameter(item()))
            .method(
                Method::action("createWithLoginRequiredAction")
                    .parameter(item())
                    .authorize(Authorize {
                        require_login: true,
                        ..Authorize::default()
                    }),
            )
            .method(
                Method::action("createWithRateLimitAction")
                    .parameter(item())
                    .rate_limit(RateLimit {
                        limit: 1,
                        interval: "10 minutes".into(),
                        ..RateLimit::default()
                    }),
            )
            .method(Method::action("showAction").parameter(item()))
            .method(Method::action("editAction").parameter(item().ignore_validation()))
            .method(Method::action("updateAction").parameter(item()))
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let extbase = context.extbase.clone();
        let files = extbase.persistence_manager().repository(REPOSITORY)?;
        match method {
            "listAction" => {
                context.assign("items", files.find_all()?.to_value()?)?;
                context.html_response(None)
            }
            "newAction" => {
                let item = extbase.create(SINGLE_FILE, Vec::new())?;
                context.assign("item", item.to_value())?;
                context.html_response(None)
            }
            "createAction" | "createWithLoginRequiredAction" | "createWithRateLimitAction" => {
                let item = arguments.required_object("item")?;
                let pid = context.settings.get(&"singleFileUploadPid".into());
                item.set_pid(pid.map_or(0, typo3_fluid_typo3::php::to_int))?;
                files.add(&item)?;
                context.redirect("list", None, None, &Array::new())
            }
            "showAction" | "editAction" => {
                context.assign("item", arguments.value("item"))?;
                context.html_response(None)
            }
            "updateAction" => {
                files.update(&arguments.required_object("item")?)?;
                context.redirect("list", None, None, &Array::new())
            }
            _ => context.unknown_action(method),
        }
    }
}
