//! Replays what `oracle/PropertyOracleTest.php` recorded of the property mapper, `ObjectAccess`,
//! the trusted properties and the file uploads.
//!
//! Regenerate with
//! `Build/Scripts/rustFunctionalOracle.sh crates/extbase/oracle/PropertyOracleTest.php`.

mod host;
mod property_classes;
mod upload_extension;

use std::rc::Rc;

use host::{Host, difference, dump, dump_errors, object, outcome, value, with_bool_names};
use indexmap::IndexMap;
use serde_json::{Map, Value as Json, json};
use typo3_extbase::domain::FILE_REFERENCE;
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::mvc::{Argument, Request};
use typo3_extbase::persistence::ObjectStorage;
use typo3_extbase::property::file_upload::{
    self, FileHandlingServiceConfiguration, FileUploadConfiguration, uploaded_file_value,
};
use typo3_extbase::property::{PropertyMappingConfiguration, trusted_properties};
use typo3_extbase::reflection::{FileUpload, ObjectAccess};
use typo3_extbase::{Error, Extbase, Registry, Result};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::resource::{Resource, of_value};
use typo3_php::datetime::TimeZone;
use typo3_php::{Array, Key, Value};
use typo3_resource::UploadedFile;

use property_classes::{ACCOUNT, CODE};

fn extbase(fixture: &Json) -> (Rc<Extbase>, Rc<Host>) {
    let host = Host::new(&fixture["environment"]);
    let folder = host.directory.join("fileadmin/user_upload");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("file.txt"), "text").unwrap();
    let registry = Registry::new([
        property_classes::type_converter_test(),
        property_classes::file_upload(),
        upload_extension::extbase_upload(),
        property_classes::extension(),
    ]);
    (Extbase::new(registry, host.clone()), host)
}

fn items(json: &Json) -> Vec<Value> {
    match value(json) {
        Value::Array(array) => array.values().cloned().collect(),
        _ => panic!("no array: {json}"),
    }
}

fn text(value: &Value) -> String {
    String::from_utf8(typo3_extbase::domain_object::string(value).unwrap()).unwrap()
}

/// Runs the recorded calls on a new configuration.
fn configuration(calls: &Json) -> Result<Option<PropertyMappingConfiguration>> {
    if calls.is_null() {
        return Ok(None);
    }
    let mut root = PropertyMappingConfiguration::default();
    for call in items(calls) {
        let Value::Array(call) = call else {
            panic!("no call");
        };
        let call: Vec<Value> = call.values().cloned().collect();
        let names: Vec<String> = call[2..]
            .iter()
            .filter(|v| !matches!(v, Value::Array(_)))
            .map(text)
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let path = text(&call[1]);
        let target = if path.is_empty() {
            &mut root
        } else {
            root.for_property(&path)?
        };
        match text(&call[0]).as_str() {
            "allowAllProperties" => target.allow_all_properties()?,
            "allowProperties" => target.allow_properties(&names)?,
            "allowAllPropertiesExcept" => target.allow_all_properties_except(&names),
            "skipProperties" => target.skip_properties(&names),
            "skipUnknownProperties" => target.skip_unknown_properties()?,
            "setMapping" => target.set_mapping(names[0], names[1]),
            "option" => target.set_type_converter_option(names[0], names[1], call[4].clone())?,
            "options" => match &call[3] {
                Value::Array(options) => target.set_type_converter_options(names[0], options),
                _ => panic!("no options"),
            },
            other => panic!("{other}"),
        };
    }
    Ok(Some(root))
}

#[test]
fn the_property_mapper_converts_like_upstream() {
    let fixture = host::fixture("property");
    let (extbase, host) = extbase(&fixture);
    let cases = fixture["convert"].as_object().unwrap();
    let mut failures = Vec::new();
    let mut unsupported = Vec::new();
    for (name, case) in cases {
        host.now.set(case["now"].as_i64().unwrap());
        let mapper = extbase.property_mapper();
        mapper.reset_messages();
        let result = configuration(&case["configuration"]).and_then(|configuration| {
            mapper.convert(
                &value(&case["source"]),
                case["target"].as_str().unwrap(),
                configuration.as_ref(),
            )
        });
        let (kind, mut actual) = outcome(result.map(|value| dump(&value)));
        if name == "file reference 1" {
            actual["properties"]["uidLocal"] = json!("@uid");
        }
        if kind == "unsupported" {
            unsupported.push(name.clone());
            continue;
        }
        if with_bool_names(&actual) != case[kind] {
            let expected = json!([case["result"], case["exception"]]);
            failures.push(difference(name, &expected, &actual));
        }
        let messages = dump_errors(&mapper.messages());
        if messages != case["messages"] {
            failures.push(difference(name, &case["messages"], &messages));
        }
    }
    host::assert_no_failures(cases.len(), &failures);
    host::assert_unsupported(unsupported, &[]);
}

/// The objects of `PropertyOracleTest::access()`.
struct Subjects {
    account: Rc<DomainObject>,
    child: Value,
    second: Value,
    third: Value,
}

impl Subjects {
    fn new(extbase: &Extbase) -> Self {
        let named = |name: &str| {
            let account = extbase.create(ACCOUNT, Vec::new()).unwrap();
            account.write("name", name).unwrap();
            account
        };
        let account = named("Account");
        let (child, second) = (named("Child").to_value(), named("Second").to_value());
        account.write("uid", 12).unwrap();
        account.write("parent", named("Parent").to_value()).unwrap();
        let attach = |property: &str, object: &Value| {
            let storage = ObjectStorage::expect(&account.read(property).unwrap()).unwrap();
            storage.attach(object, Value::Null).unwrap();
        };
        attach("children", &child);
        attach("children", &second);
        attach("codes", &code(extbase, "one"));
        Self {
            account,
            child,
            second,
            third: named("Third").to_value(),
        }
    }

    fn subject(&self, name: &str, extbase: &Extbase) -> Value {
        match name {
            "account" => self.account.to_value(),
            "storage" => self.account.read("children").unwrap(),
            "code" => code(extbase, "one"),
            _ => {
                let nested: Array = [("x", "y")].into_iter().collect();
                let mut array = Array::new();
                array.insert("name", "x");
                array.insert(0, "zero");
                array.insert("nested", nested);
                array.insert("account", self.account.to_value());
                array.into()
            }
        }
    }

    fn value(&self, name: &str, extbase: &Extbase) -> Value {
        let storage = |objects: &[&Value]| {
            let storage = ObjectStorage::new();
            for object in objects {
                storage.attach(object, Value::Null).unwrap();
            }
            storage.to_value()
        };
        let date = |immutable| {
            let zone = TimeZone::Offset(0);
            Value::object(PhpDateTime::new(1_700_000_000, zone, immutable))
        };
        match name {
            "date" => date(false),
            "immutable" => date(true),
            "storage" => storage(&[&code(extbase, "new")]),
            "childStorage" => storage(&[&self.child, &self.third]),
            "emptyStorage" => storage(&[]),
            "childArray" => [self.third.clone(), self.second.clone()]
                .into_iter()
                .collect::<Array>()
                .into(),
            "otherAccount" => self.third.clone(),
            "otherCode" => code(extbase, "new"),
            other => panic!("{other}"),
        }
    }
}

fn code(extbase: &Extbase, code: &str) -> Value {
    extbase.create(CODE, vec![code.into()]).unwrap().to_value()
}

fn access(case: &[Value], subjects: &Subjects, extbase: &Extbase) -> Result<Json> {
    let subject = subjects.subject(&text(&case[1]), extbase);
    let name = text(&case[2]);
    Ok(match text(&case[0]).as_str() {
        "getProperty" => dump(&ObjectAccess::get_property(&subject, &name)?),
        "getPropertyPath" => dump(&ObjectAccess::get_property_path(&subject, &name)?),
        "isPropertyGettable" => json!(ObjectAccess::is_property_gettable(&subject, &name)?),
        "isPropertySettable" => {
            json!(ObjectAccess::is_property_settable(&object(&subject), &name))
        }
        "getGettableProperties" => dump(&ObjectAccess::get_gettable_properties(&subject)?.into()),
        "getGettablePropertyNames" => {
            let names = ObjectAccess::get_gettable_property_names(object(&subject).schema());
            dump(&names.iter().map(String::as_str).collect::<Array>().into())
        }
        "setProperty" => {
            let value = match &case[3] {
                Value::Array(array) if array.contains_key(&Key::from("value")) => {
                    let name = text(array.get(&Key::from("value")).unwrap());
                    subjects.value(&name, extbase)
                }
                value => value.clone(),
            };
            json!(ObjectAccess::set_property(&subject, &name, value)?)
        }
        other => panic!("{other}"),
    })
}

#[test]
fn object_access_reads_and_writes_like_upstream() {
    let fixture = host::fixture("property");
    let (extbase, _host) = extbase(&fixture);
    let cases = fixture["access"].as_array().unwrap();
    let mut failures = Vec::new();
    let mut unsupported = Vec::new();
    for case in cases {
        let subjects = Subjects::new(&extbase);
        let before = dump(&subjects.account.to_value());
        let name = case["case"].to_string();
        let (kind, actual) = outcome(access(&items(&case["case"]), &subjects, &extbase));
        if kind == "unsupported" {
            unsupported.push(name);
            continue;
        }
        if with_bool_names(&actual) != case[kind] {
            let expected = json!([case["result"], case["exception"]]);
            failures.push(difference(&name, &expected, &actual));
        }
        let after = dump(&subjects.account.to_value());
        let changes: Map<String, Json> = after["properties"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(name, value)| before["properties"][*name] != **value)
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let expected = case.get("changes").cloned().unwrap_or(json!({}));
        if Json::Object(changes.clone()) != expected {
            failures.push(difference(&name, &expected, &Json::Object(changes)));
        }
    }
    host::assert_no_failures(cases.len(), &failures);
    host::assert_unsupported(unsupported, &[]);
}

fn strings(json: &Json) -> Vec<&str> {
    let list = json.as_array().unwrap();
    list.iter().map(|s| s.as_str().unwrap()).collect()
}

#[test]
fn trusted_properties_tokens_are_the_same() {
    let fixture = host::fixture("property");
    let (extbase, _host) = extbase(&fixture);
    let cases = fixture["tokens"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let prefix = case["case"][1].as_str().unwrap();
        let names = strings(&case["case"][0]);
        let token = trusted_properties::generate_token(&extbase, &names, prefix);
        let (kind, actual) = outcome(token.map(|token| json!(token)));
        if actual != case[kind] {
            failures.push(difference(&case["case"].to_string(), case, &actual));
        }
    }
    host::assert_no_failures(cases.len(), &failures);
}

#[test]
fn trusted_properties_decide_what_a_request_may_map() {
    let fixture = host::fixture("property");
    let (extbase, _host) = extbase(&fixture);
    let cases = fixture["trusted"].as_object().unwrap();
    let mut failures = Vec::new();
    for (name, case) in cases {
        let argument = Argument {
            name: "account".into(),
            data_type: ACCOUNT.into(),
            required: false,
            default_value: Value::Null,
            property_mapping_configuration: PropertyMappingConfiguration::default(),
        };
        let mut arguments: IndexMap<String, Argument> =
            [("account".to_string(), argument)].into_iter().collect();
        extbase.property_mapper().reset_messages();
        let token = value(&case["token"]);
        let result =
            trusted_properties::initialize_property_mapping(&extbase, &token, &mut arguments)
                .and_then(|()| {
                    extbase.property_mapper().convert(
                        &value(&case["source"]),
                        ACCOUNT,
                        Some(&arguments["account"].property_mapping_configuration),
                    )
                });
        let (kind, actual) = outcome(result.map(|value| dump(&value)));
        if actual != case[kind] {
            failures.push(difference(name, case, &actual));
        }
    }
    host::assert_no_failures(cases.len(), &failures);
}

const UPLOADS: &str = "typo3/sysext/extbase/Tests/Functional/Mvc/Controller/Fixture/Uploads";

/// The uploaded files of a case by property, stored in the test instance.
fn uploaded_files(case: &Json, host: &Host) -> Array {
    let directory = host.directory.join("typo3temp/uploads");
    std::fs::create_dir_all(&directory).unwrap();
    let mut uploaded = Array::new();
    let source = |name: &str| std::fs::read(host::repository().join(UPLOADS).join(name)).unwrap();
    for (property, files) in case["files"].as_object().unwrap() {
        let mut list = Array::new();
        for (index, file) in files.as_array().unwrap().iter().enumerate() {
            let data = match file[0].as_str().unwrap() {
                "big" => [source("test.jpg"), vec![0; 2 * 1024 * 1024]].concat(),
                name => source(name),
            };
            let name = format!("{property}{index}");
            std::fs::write(directory.join(&name), &data).unwrap();
            list.push(uploaded_file_value(UploadedFile {
                temporary_path: format!("/instance/typo3temp/uploads/{name}"),
                size: data.len() as i64,
                error: 0,
                client_filename: file[1].as_str().unwrap().into(),
                client_media_type: "application/octet-stream".into(),
                is_array: false,
            }));
        }
        uploaded.insert(property.as_str(), list);
    }
    uploaded
}

fn without_random(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(dash) = rest.find('-') {
        let (before, after) = rest.split_at(dash + 1);
        out.push_str(before);
        let hex = after
            .bytes()
            .take_while(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
            .count();
        let ends = after[hex..].starts_with(['.', '"']);
        rest = if hex == 16 && ends {
            out.push_str("@random");
            &after[hex..]
        } else {
            after
        };
    }
    out + rest
}

fn references(value: &Value) -> Vec<Json> {
    let mut found = Vec::new();
    for property in object(value).get_properties().values() {
        let list = match ObjectStorage::from_value(property) {
            Some(storage) => storage.to_vec().unwrap(),
            None => vec![property.clone()],
        };
        for reference in list.iter().filter_map(DomainObject::from_value) {
            if reference.uid().is_some() {
                continue;
            }
            let resource = reference.read("originalResource").unwrap();
            let Some((Resource::Reference(reference), _)) = of_value(&resource) else {
                panic!("no file reference");
            };
            let uid = text(&reference.reference_property("uid").unwrap());
            found.push(json!([
                reference.original_file().identifier(),
                uid.starts_with("NEW_")
            ]));
        }
    }
    found
}

/// The steps of `PropertyOracleTest::upload()`; the record gets what the oracle records.
fn upload(
    case: &Json,
    extbase: &Extbase,
    host: &Host,
    record: &mut Map<String, Json>,
) -> Result<()> {
    let options = &case["options"];
    let class = case["class"].as_str().unwrap();
    let uploaded = uploaded_files(case, host);
    // GeneralUtility::getClassName()
    let implementation = class.replace("\\ModelWith", "\\XClassForModelWith");
    let subject = extbase.create(&implementation, Vec::new())?;
    if options["existing"] != 0 {
        let reference = extbase.create(FILE_REFERENCE, Vec::new())?;
        reference.write("uid", options["existing"].as_i64().unwrap())?;
        if subject.schema().has_property("file") {
            subject.write("file", reference.to_value())?;
        } else {
            let storage = ObjectStorage::expect(&subject.read("files")?)?;
            storage.attach(&reference.to_value(), Value::Null)?;
        }
    }
    if options["account"] != 0 {
        let uid = options["account"].to_string();
        let account = property_classes::stored_account(extbase, &uid, ACCOUNT)?.unwrap();
        subject.write("account", account.to_value())?;
    }
    let subject = subject.to_value();
    let deletions: Array = strings(&case["deletions"]).into_iter().collect();
    let nest = |name: &str, value: Array| -> Array { [(name, value)].into_iter().collect() };
    *host.parsed_body.borrow_mut() = Some(nest(
        "tx_extbaseupload_pi1",
        nest("@delete", nest("item", deletions.clone())),
    ));
    let mut mapping = PropertyMappingConfiguration::default();
    if options["trusted"] == true {
        let mut names = vec!["uid"];
        names.extend(
            case["files"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str),
        );
        mapping.allow_properties(&names)?;
    }
    let method = options["method"].as_str().unwrap();
    let mut handling = FileHandlingServiceConfiguration::default();
    let configured = options["configured"] == true;
    let upload_method = if configured { "POST" } else { method };
    file_upload::initialize_uploads(upload_method, class, &mut mapping, &mut handling, extbase)?;
    let request = Request {
        original_request: (options["originalRequest"] == true).then(Rc::default),
        ..Request::default()
    };
    file_upload::initialize_deletions(
        method,
        &request,
        "tx_extbaseupload_pi1",
        "item",
        &subject,
        &mut handling,
        extbase,
    )?;
    if let Some(name) = options["add"].as_str() {
        let mut upload = FileUploadConfiguration::new(name);
        upload.upload_folder = "1:/user_upload/".into();
        let resolver = extbase.validator_resolver();
        upload
            .validators
            .push(resolver.create_validator("FileName", &Array::new())?);
        handling.uploads.push(upload);
    }
    if options["createFolder"] == false {
        let upload = handling.upload_for_property("file").unwrap();
        upload.create_upload_folder_if_not_exist = false;
    }
    let configured = handling.uploads.iter().map(|upload| {
        let validators = upload.validators.iter().map(|v| v.class_name.as_str());
        json!([
            upload.property_name,
            upload.upload_folder,
            upload.min_files,
            upload.max_files,
            upload.add_random_suffix,
            upload.create_upload_folder_if_not_exist,
            upload.duplication_behavior.value(),
            validators.collect::<Vec<_>>(),
            mapping.should_skip(&upload.property_name),
        ])
    });
    record.insert("configured".into(), configured.collect());
    let deleted = handling.deletions().iter().map(|deletion| json!(deletion));
    record.insert("deleted".into(), deleted.collect());
    let result = handling.validate(&subject, &uploaded, extbase)?;
    record.insert("errors".into(), dump_errors(&result));
    if result.has_errors() {
        return Ok(());
    }
    if !deletions.is_empty() {
        let applied = file_upload::apply_deletions(&handling);
        assert_eq!(applied.is_ok(), handling.deletions().is_empty());
        return Ok(());
    }
    file_upload::map_uploaded_files(&subject, &mapping, &handling, &uploaded, extbase)?;
    record.insert("value".into(), dump(&subject));
    let references = references(&subject);
    if !references.is_empty() {
        record.insert("references".into(), references.into());
    }
    Ok(())
}

#[test]
fn upload_configurations_are_checked() {
    let fixture = host::fixture("property");
    let (extbase, _host) = extbase(&fixture);
    let cases = fixture["uploadConfigurations"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let Value::Array(validation) = value(&case["validation"]) else {
            panic!("no validation");
        };
        let attribute = FileUpload {
            upload_folder: case["folder"].as_str().unwrap().into(),
            ..FileUpload::new(validation)
        };
        let name = case["property"].as_str().unwrap();
        let configuration = FileUploadConfiguration::of_attribute(name, &attribute, &extbase)
            .and_then(|upload| {
                upload.ensure_valid(case["target"].as_str().unwrap())?;
                let validators = upload.validators.iter();
                let validators: Vec<Json> = validators
                    .map(|v| json!([v.class_name, dump(&v.options.clone().into())]))
                    .collect();
                Ok(json!([upload.min_files, upload.max_files, validators]))
            });
        let (kind, actual) = outcome(configuration);
        if with_sorted_options(&actual) != with_sorted_options(&case[kind]) {
            failures.push(difference(&case.to_string(), &case[kind], &actual));
        }
    }
    host::assert_no_failures(cases.len(), &failures);
}

/// The options of validators in one order: the port lists the messages last.
fn with_sorted_options(json: &Json) -> Json {
    let mut json = json.clone();
    if let Some(validators) = json.get_mut(2).and_then(Json::as_array_mut) {
        for validator in validators {
            let options = validator[1]["array"].as_array_mut().unwrap();
            options.sort_by_key(|option| option[0].to_string());
        }
    }
    json
}

#[test]
fn forms_need_an_encryption_key() {
    let mut fixture = host::fixture("property");
    fixture["environment"]["confVars"]["SYS"]["encryptionKey"] = json!("");
    let (extbase, _host) = extbase(&fixture);
    let token = trusted_properties::generate_token(&extbase, &["a"], "");
    assert!(matches!(token, Err(Error::Unsupported(_))));
}

#[test]
fn converters_must_not_compete() {
    let fixture = host::fixture("property");
    let host = Host::new(&fixture["environment"]);
    let twice = property_classes::competing_converter();
    let registry = Registry::new([property_classes::type_converter_test(), twice]);
    let extbase = Extbase::new(registry, host);
    let error = extbase
        .property_mapper()
        .convert(&"x".into(), "string", None)
        .unwrap_err();
    assert_eq!(error.code(), 1297951378);
}

fn stored_files(host: &Host) -> Vec<Json> {
    use sha1::{Digest, Sha1};
    let root = host.directory.join("fileadmin");
    let mut directories = vec![root.clone()];
    let mut files = Vec::new();
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                directories.push(path);
                continue;
            }
            let hash = Sha1::digest(std::fs::read(&path).unwrap());
            let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
            let name = path.strip_prefix(&root).unwrap().to_string_lossy();
            files.push((name.into_owned(), hash));
        }
    }
    let random_last = |name: &str| without_random(name).replace("-@random", "");
    files.sort_by(|(a, _), (b, _)| random_last(a).as_bytes().cmp(random_last(b).as_bytes()));
    files.iter().map(|file| json!(file)).collect()
}

fn file_rows(host: &Host) -> Vec<Json> {
    let sql = "SELECT storage, type, identifier, extension, mime_type, name, size, missing FROM sys_file ORDER BY uid";
    let rows = host.connection.fetch_all(sql, &[]).unwrap();
    rows.iter()
        .map(|row| {
            row.iter()
                .map(|(column, value)| {
                    let value = match value {
                        typo3_database::Value::Null => Json::Null,
                        typo3_database::Value::Int(int) => json!(int),
                        typo3_database::Value::Float(float) => json!(float),
                        typo3_database::Value::Text(text) => json!(text),
                        other => panic!("{other:?}"),
                    };
                    (column.clone(), value)
                })
                .collect::<Map<_, _>>()
                .into()
        })
        .collect()
}

#[test]
fn uploads_are_checked_and_stored_like_upstream() {
    let fixture = host::fixture("property");
    let cases = fixture["uploads"].as_object().unwrap();
    let mut failures = Vec::new();
    let mut unsupported = Vec::new();
    for (name, case) in cases {
        let (extbase, host) = extbase(&fixture);
        let mut record = Map::new();
        match upload(case, &extbase, &host, &mut record) {
            Ok(()) => {}
            Err(Error::Unsupported(what)) => {
                unsupported.push(format!("{name}: {what}"));
                continue;
            }
            Err(error) => {
                record.insert("exception".into(), outcome(Err(error)).1);
            }
        }
        record.insert("stored".into(), stored_files(&host).into());
        record.insert("rows".into(), file_rows(&host).into());
        let mut text = without_random(&Json::Object(record).to_string());
        for uid in 1..9 {
            text = text.replace(&format!("\"uidLocal\":{uid}"), "\"uidLocal\":\"@uid\"");
        }
        let actual: Json = serde_json::from_str(&text).unwrap();
        for key in [
            "configured",
            "deleted",
            "errors",
            "value",
            "references",
            "exception",
            "stored",
            "rows",
        ] {
            if actual[key] != case[key] {
                let what = format!("{name}: {key}");
                failures.push(difference(&what, &case[key], &actual[key]));
            }
        }
    }
    host::assert_no_failures(cases.len(), &failures);
    host::assert_unsupported(unsupported, &[]);
}
