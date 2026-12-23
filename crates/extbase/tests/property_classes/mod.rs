//! The classes of `oracle/PropertyFixtures.php` and the fixture extensions `type_converter_test`,
//! `file_upload` and `extbase_upload` of `sysext/extbase`.

use std::rc::Rc;

use typo3_extbase::domain::FILE_REFERENCE;
use typo3_extbase::domain_object::{BackedEnum, DomainObject, string};
use typo3_extbase::persistence::ObjectStorage;
use typo3_extbase::property::{
    Converted, PERSISTENT_OBJECT_CONVERTER, PersistentObjectConverter,
    PropertyMappingConfiguration, TypeConverter,
};
use typo3_extbase::reflection::{
    ClassSchema, FileUpload, Method, Parameter, Property, Type, Types,
};
use typo3_extbase::{Extbase, Extension, Result};
use typo3_php::{Array, Value};
use typo3_resource::DuplicationBehavior;

macro_rules! own {
    ($name:literal) => {
        concat!("TYPO3Rust\\ExtbaseOracle\\", $name)
    };
}
macro_rules! animal {
    ($name:literal) => {
        concat!("TYPO3Tests\\TypeConverterTest\\Domain\\Model\\", $name)
    };
}

pub const ACCOUNT: &str = own!("Account");
pub const CODE: &str = own!("Code");
const GRADE: &str = own!("Grade");

fn schemas() -> Vec<ClassSchema> {
    let untyped = |name| Property::untyped(name);
    let string = |name| Parameter::new(name, Type::string());
    let write_name = |object: &DomainObject, arguments: &[Value]| {
        object.write("name", arguments[0].clone())?;
        Ok(Value::Null)
    };
    let write_both = |object: &DomainObject, arguments: &[Value]| {
        object.write("name", arguments[0].clone())?;
        object.write("color", arguments[1].clone())?;
        Ok(Value::Null)
    };
    let nothing = |_: &DomainObject, _: &[Value]| Ok(Value::Null);
    let account = account();
    let replaced = ClassSchema::entity(own!("ReplacedAccount"))
        .property(Property::new("name", Type::string()).default(""))
        .accessors("name");
    vec![
        ClassSchema::plain(own!("PublicName")).property(untyped("name").public()),
        ClassSchema::plain(own!("ConstructorName"))
            .property(untyped("name").private())
            .method(Method::new("__construct", write_name).parameter(string("name")))
            .getter("name"),
        ClassSchema::plain(own!("SetterName"))
            .property(untyped("name").private())
            .setter("name", Type::string())
            .getter("name"),
        ClassSchema::plain(own!("Nothing")),
        ClassSchema::plain(own!("EmptyConstructor")).method(Method::new("__construct", nothing)),
        ClassSchema::plain(own!("UntypedConstructor")).method(
            Method::new("__construct", nothing)
                .parameter(Parameter::untyped("name").default(Value::Null)),
        ),
        ClassSchema::plain(own!("UntypedSetter"))
            .method(Method::new("setName", nothing).parameter(Parameter::untyped("name"))),
        ClassSchema::plain(own!("HiddenName"))
            .property(Property::new("name", Type::string()).private()),
        ClassSchema::plain(own!("OptionalArgument"))
            .property(untyped("name").public())
            .property(untyped("color").public())
            .method(
                Method::new("__construct", write_both)
                    .parameter(string("name"))
                    .parameter(Parameter::new("color", Type::string().nullable()).default("red")),
            ),
        ClassSchema::plain(own!("MandatoryArgument"))
            .property(untyped("name").public())
            .property(untyped("color").public())
            .method(
                Method::new("__construct", write_both)
                    .parameter(string("name"))
                    .parameter(string("color")),
            ),
        ClassSchema::value_object(CODE)
            .property(Property::new("code", Type::string()).default(""))
            .method(
                Method::new("__construct", |object, arguments| {
                    object.write("code", arguments[0].clone())?;
                    Ok(Value::Null)
                })
                .parameter(string("code")),
            )
            .getter("code"),
        ClassSchema::extending(own!("SpecialAccount"), &account)
            .property(Property::new("extra", Type::string()).default(""))
            .accessors("extra"),
        account,
        ClassSchema::extending(own!("ReplacingAccount"), &replaced)
            .property(Property::new("extra", Type::string()).default("replaced")),
        replaced,
        half_upload(),
    ]
}

fn half_upload() -> ClassSchema {
    let single = || {
        let rule = [("maxFiles", 1)].into_iter().collect();
        upload(rule, "1:/user_upload/")
    };
    let reference = || Type::object(FILE_REFERENCE).nullable();
    ClassSchema::entity(own!("HalfUpload"))
        .property(
            Property::new("withoutGetter", reference())
                .default(Value::Null)
                .file_upload(single()),
        )
        .property(
            Property::new("withoutSetter", reference())
                .default(Value::Null)
                .file_upload(single()),
        )
        .property(
            Property::new("text", Type::string())
                .default("")
                .file_upload(single()),
        )
        .property(Property::new("account", Type::object(ACCOUNT).nullable()).default(Value::Null))
        .accessors("account")
        .setter("withoutGetter", reference())
        .getter("withoutSetter")
        .accessors("text")
}

/// `$child->setName($child->getName() . $suffix)`.
fn rename(child: &Value, suffix: &str) -> Result<()> {
    let child = DomainObject::from_value(child).expect("an account");
    let name = [&string(&child.read("name")?)?, suffix.as_bytes()].concat();
    child.write("name", name)
}

fn account() -> ClassSchema {
    let nullable = |t: Type| t.nullable();
    let null = |name, t: Type| Property::new(name, nullable(t)).default(Value::Null);
    let child = || Parameter::new("child", Type::object(ACCOUNT));
    ClassSchema::entity(ACCOUNT)
        .property(Property::new("name", Type::string()).default(""))
        .property(null("age", Type::int()))
        .property(Property::new("level", Type::int()).default(0))
        .property(Property::new("ratio", Type::float()).default(0.5))
        .property(Property::new("active", Type::bool()).default(false))
        .property(Property::new("admin", Type::bool()).default(false))
        .property(Property::new("options", Type::array()).default(Array::new()))
        .property(null("born", Type::date_time()))
        .property(null("seen", Type::object("DateTimeImmutable")))
        .property(Property::new("note", Type::string()).default("").public())
        .property(Property::new("count", Type::int()).default(0).public())
        .property(null("parent", Type::object(ACCOUNT)))
        .property(Property::new("children", Type::object_storage(ACCOUNT)))
        .property(Property::new("codes", Type::object_storage(CODE)))
        .property(null("grade", Type::object(GRADE)))
        .property(null("code", Type::object(CODE)))
        .property(Property::new("secret", Type::string()).default("secret"))
        .property(Property::new("first_name", Type::string()).default(""))
        .property(Property::new("lateText", Type::string()))
        .property(Property::untyped("untyped"))
        .property(
            Property::new(
                "either",
                Types::union([Type::int(), Type::string()]).nullable(),
            )
            .default(Value::Null),
        )
        .method(Method::new("__construct", |account, _| {
            account.write("children", ObjectStorage::new().to_value())?;
            account.write("codes", ObjectStorage::new().to_value())?;
            Ok(Value::Null)
        }))
        .accessors("name")
        .accessors("age")
        .accessors("level")
        .accessors("ratio")
        .method(Method::new("isActive", |account, _| account.read("active")))
        .setter("active", Type::bool())
        .method(Method::new("isAdmin", |account, _| account.read("admin")))
        .accessors("options")
        .accessors("born")
        .accessors("seen")
        .accessors("parent")
        .getter("children")
        .method(
            Method::new("addChild", |account, arguments| {
                rename(&arguments[0], " (added)")?;
                ObjectStorage::expect(&account.read("children")?)?
                    .attach(&arguments[0], Value::Null)?;
                Ok(Value::Null)
            })
            .parameter(child()),
        )
        .method(
            Method::new("removeChild", |account, arguments| {
                rename(&arguments[0], " (removed)")?;
                ObjectStorage::expect(&account.read("children")?)?.detach(&arguments[0])?;
                Ok(Value::Null)
            })
            .parameter(child()),
        )
        .accessors("codes")
        .adder(
            "addCode",
            "codes",
            Parameter::new("code", Type::object(CODE)),
        )
        .accessors("grade")
        .accessors("code")
        .method(Method::new("getSecret", |account, _| account.read("secret")).protected())
        .method(
            Method::new("setSecret", |account, arguments| {
                account.write("secret", arguments[0].clone())?;
                Ok(Value::Null)
            })
            .protected()
            .parameter(Parameter::new("secret", Type::string())),
        )
        .method(Method::new("getFirstName", |account, _| {
            account.read("first_name")
        }))
        .method(
            Method::new("setFirstName", |account, arguments| {
                account.write("first_name", arguments[0].clone())?;
                Ok(Value::Null)
            })
            .parameter(Parameter::new("firstName", Type::string())),
        )
        .accessors("lateText")
        .getter("untyped")
        .method(
            Method::new("setUntyped", |account, arguments| {
                account.write("untyped", arguments[0].clone())?;
                Ok(Value::Null)
            })
            .parameter(Parameter::untyped("untyped")),
        )
        .accessors("either")
        .method(Method::new("hasParent", |account, _| {
            Ok((!account.read("parent")?.is_null()).into())
        }))
        .method(Method::new("getLabel", |account, _| {
            Ok([b"label of ", &string(&account.read("name")?)?[..]]
                .concat()
                .into())
        }))
        .method(Method::new("setNothing", |_, _| Ok(Value::Null)))
        .method(
            Method::new("setPair", |_, _| Ok(Value::Null))
                .parameter(Parameter::new("first", Type::string()))
                .parameter(Parameter::new("second", Type::string())),
        )
        .method(
            Method::new("getWith", |_, arguments| Ok(arguments[0].clone()))
                .parameter(Parameter::new("argument", Type::string())),
        )
}

/// The accounts 1 to 3, like `PropertyOracleTest::account()`.
pub fn stored_account(
    extbase: &Extbase,
    identifier: &str,
    class: &str,
) -> Result<Option<Rc<DomainObject>>> {
    let uid: i64 = identifier.parse().unwrap_or(0);
    if !extbase.class_schema(class)?.is_a(ACCOUNT) || !(1..=3).contains(&uid) {
        return Ok(None);
    }
    let account = extbase.create(class, Vec::new())?;
    account.write("uid", uid)?;
    account.write("pid", 1)?;
    account.write("name", format!("Account {uid}"))?;
    if uid == 1 {
        let child = extbase.create(ACCOUNT, Vec::new())?;
        child.write("name", "Child")?;
        ObjectStorage::expect(&account.read("children")?)?
            .attach(&child.to_value(), Value::Null)?;
    }
    Ok(Some(account))
}

pub fn extension() -> Extension {
    let grade = BackedEnum::new(GRADE, [("Low", "low"), ("High", "high")]);
    let extension = Extension::new("property_oracle")
        .enumeration(grade)
        .enumeration(BackedEnum::new(own!("Size"), [("Small", 1), ("Large", 2)]))
        .enumeration(BackedEnum::unbacked(own!("Suit"), ["Hearts", "Spades"]))
        .type_converter(
            PERSISTENT_OBJECT_CONVERTER,
            PersistentObjectConverter::with_loader(Rc::new(stored_account)),
        );
    schemas().into_iter().fold(extension, Extension::class)
}

/// A converter of `type_converter_test` for one target type.
struct FixedConverter {
    source: [&'static str; 1],
    target: &'static str,
}

impl TypeConverter for FixedConverter {
    fn source_types(&self) -> &[&str] {
        &self.source
    }

    fn target_type(&self) -> &str {
        self.target
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        _: &Value,
        _: &str,
        _: &Array,
        _: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<Converted> {
        Ok(Converted::Value(if self.source == ["integer"] {
            Array::new().into()
        } else {
            extbase.create(self.target, Vec::new())?.to_value()
        }))
    }
}

/// A converter with the types and priority of the one for `Cat`.
pub fn competing_converter() -> Extension {
    let converter = FixedConverter {
        source: ["string"],
        target: animal!("Cat"),
    };
    Extension::new("competing").type_converter("Competing\\CatTypeConverter", converter)
}

pub fn type_converter_test() -> Extension {
    let null = |name, t: Type| Property::new(name, t.nullable()).default(Value::Null);
    let animal = ClassSchema::plain(animal!("Animal"))
        .property(null("name", Type::string()))
        .getter("name")
        .setter("name", Type::string());
    let cat = ClassSchema::extending(animal!("Cat"), &animal)
        .property(null("color", Type::string()))
        .property(null("height", Type::int()))
        .property(null("numberOfEars", Type::int()))
        .accessors("color")
        .accessors("height")
        .accessors("numberOfEars");
    let storages = |name| {
        Method::new(name, |home, _| {
            home.write("cats", ObjectStorage::new().to_value())?;
            home.write("horses", ObjectStorage::new().to_value())?;
            Ok(Value::Null)
        })
    };
    let cat_parameter = || Parameter::new("cat", Type::object(animal!("Cat")));
    let horse_parameter = || Parameter::new("horse", Type::object(animal!("Horse")));
    let home = ClassSchema::plain(animal!("Home"))
        .property(Property::new("cats", Type::object_storage(animal!("Cat"))))
        .property(Property::new(
            "horses",
            Type::object_storage(animal!("Horse")),
        ))
        .method(storages("__construct"))
        .method(storages("initializeObject"))
        .accessors("cats")
        .adder("addCat", "cats", cat_parameter())
        .remover("removeCat", "cats", cat_parameter())
        .accessors("horses")
        .adder("addHorse", "horses", horse_parameter())
        .remover("removeHorse", "horses", horse_parameter());
    let converter = |source, target| FixedConverter {
        source: [source],
        target,
    };
    let class =
        |name: &str| format!("TYPO3Tests\\TypeConverterTest\\Property\\TypeConverter\\{name}");
    Extension::new("type_converter_test")
        .class(ClassSchema::extending(animal!("Dog"), &animal))
        .class(animal)
        .class(cat)
        .class(home)
        .class(
            ClassSchema::plain(animal!("Animals"))
                .property(Property::new(
                    "collection",
                    Type::object_storage(animal!("Animal")),
                ))
                .accessors("collection"),
        )
        .class(
            ClassSchema::entity(animal!("Horse"))
                .property(null("color", Type::string()))
                .accessors("color"),
        )
        .class(ClassSchema::plain(animal!("Countable")).implements("Countable"))
        .class(
            ClassSchema::plain(own!("ExtendedCountable"))
                .implements(animal!("ExtendedCountableInterface"))
                .implements("Countable"),
        )
        .type_converter(
            &class("AnimalTypeConverter"),
            converter("string", animal!("Animal")),
        )
        .type_converter(
            &class("CatTypeConverter"),
            converter("string", animal!("Cat")),
        )
        .type_converter(
            &class("CountableTypeConverter"),
            converter("integer", "Countable"),
        )
        .type_converter(
            &class("ExtendedCountableTypeConverter"),
            converter("integer", animal!("ExtendedCountableInterface")),
        )
}

fn options<V: Into<Value>>(entries: impl IntoIterator<Item = (&'static str, V)>) -> Array {
    entries.into_iter().map(|(k, v)| (k, v.into())).collect()
}

fn mime_types(types: &[&str]) -> Value {
    let types: Array = types.iter().copied().collect();
    options([("allowedMimeTypes", types)]).into()
}

fn upload(validation: Array, folder: &str) -> FileUpload {
    FileUpload {
        upload_folder: folder.into(),
        ..FileUpload::new(validation)
    }
}

fn file(upload: FileUpload) -> Property {
    Property::new("file", Type::object(FILE_REFERENCE).nullable())
        .default(Value::Null)
        .file_upload(upload)
}

fn files(schema: ClassSchema, upload: FileUpload, element: &str) -> ClassSchema {
    let storages = |name| {
        Method::new(name, |object, _| {
            object.write("files", ObjectStorage::new().to_value())?;
            Ok(Value::Null)
        })
    };
    schema
        .property(Property::new("files", Type::object_storage(element)).file_upload(upload))
        .method(storages("__construct"))
        .method(storages("initializeObject"))
        .accessors("files")
}

pub fn file_upload() -> Extension {
    macro_rules! class {
        ($name:literal) => {
            concat!("TYPO3Tests\\FileUpload\\Domain\\Model\\", $name)
        };
    }
    let validation = |max_files: Option<i64>, types: &[&str]| -> Array {
        let mut rules = options([("required", true)]);
        if let Some(max_files) = max_files {
            rules.insert("maxFiles", max_files);
        }
        rules.insert("fileSize", options([("minimum", "0K"), ("maximum", "2M")]));
        rules.insert("mimeType", mime_types(types));
        rules
    };
    const IMAGES: &[&str] = &["image/jpeg", "image/png"];
    let single = || {
        file(upload(
            validation(Some(1), IMAGES),
            "1:/user_upload/folder_for_file/",
        ))
    };
    let textfield = ClassSchema::entity(class!("ModelWithTextfield"))
        .property(
            Property::new("textfield", Type::string())
                .default("")
                .validate("NotEmpty"),
        )
        .accessors("textfield");
    Extension::new("file_upload")
        .class(
            ClassSchema::entity(class!("FileReferencePropertySingle"))
                .property(single())
                .accessors("file"),
        )
        .class(files(
            ClassSchema::entity(class!("FileReferencePropertyMultiple")),
            upload(
                validation(Some(2), IMAGES),
                "1:/user_upload/folder_for_files/",
            ),
            FILE_REFERENCE,
        ))
        .class(files(
            ClassSchema::entity(class!("FileUploadMultipleProperties"))
                .property(single())
                .accessors("file"),
            upload(
                validation(None, &["image/jpeg"]),
                "1:/user_upload/folder_for_files/",
            ),
            FILE_REFERENCE,
        ))
        .class(files(
            ClassSchema::entity(class!("Dto\\FileUploadObjectStorageUploadedFile")),
            upload(validation(Some(99), &["image/jpeg"]), ""),
            "TYPO3\\CMS\\Core\\Http\\UploadedFile",
        ))
        .class(
            ClassSchema::extending(class!("XClassForModelWithTextfield"), &textfield)
                .property(single())
                .accessors("file"),
        )
        .class(textfield)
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
        ..upload(validation, "1:/user_upload/")
    };
    let mut schema = ClassSchema::entity("TYPO3Tests\\ExtbaseUpload\\Domain\\Model\\Singlefile")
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
    let schema = schema.method(Method::new("__construct", move |object, _| {
        for property in &multiple {
            object.write(property, ObjectStorage::new().to_value())?;
        }
        Ok(Value::Null)
    }));
    Extension::new("extbase_upload").class(schema)
}
