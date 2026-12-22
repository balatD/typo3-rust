//! The fixture extensions `parent_child_translation`, `test_data_mapper`, `test_startingpoint` and
//! `test_json_fields` and the fixture classes of the mapper tests, declared in Rust.

use typo3_extbase::domain_object::BackedEnum;
use typo3_extbase::persistence::{ObjectStorage, RepositoryDefinition, SortDirection};
use typo3_extbase::reflection::{ClassSchema, Method, Property, Type, Types};
use typo3_extbase::{Error, Extension, Result};
use typo3_php::format::json_encode;
use typo3_php::{Array, Object, Value};

fn text(name: &str) -> Property {
    Property::new(name, Type::string()).default("")
}

fn nullable(name: &str, class: &str) -> Property {
    Property::new(name, Type::object(class).nullable()).default(Value::Null)
}

pub fn parent_child_translation() -> Extension {
    const CHILD: &str = "TYPO3Tests\\ParentChildTranslation\\Domain\\Model\\Child";
    const SQUEEZE: &str = "TYPO3Tests\\ParentChildTranslation\\Domain\\Model\\Squeeze";
    let titled = |class| {
        ClassSchema::entity(class)
            .property(text("title"))
            .accessors("title")
    };
    let with_child = |schema: ClassSchema| {
        schema
            .property(nullable("child", CHILD))
            .getter("child")
            .setter("child", Type::object(CHILD))
    };
    let main = with_child(titled(
        "TYPO3Tests\\ParentChildTranslation\\Domain\\Model\\Main",
    ))
    .property(
        Property::new("squeeze", Type::object_storage(SQUEEZE))
            .lazy()
            .cascade_remove(),
    )
    .method(Method::new("initializeObject", |main, _| {
        main.write("squeeze", ObjectStorage::new().to_value())?;
        Ok(Value::Null)
    }))
    .method(Method::new("__construct", |main, _| {
        main.call("initializeObject", Vec::new())
    }))
    .accessors("squeeze");
    Extension::new("parent_child_translation")
        .class(titled(CHILD))
        .class(with_child(titled(SQUEEZE)))
        .class(main)
        .repository(
            RepositoryDefinition::new(
                "TYPO3Tests\\ParentChildTranslation\\Domain\\Repository\\MainRepository",
            )
            .order_by("uid", SortDirection::Ascending)
            .query_settings(|settings| settings.respect_storage_page = false),
        )
}

const CUSTOM_DATE_TIME: &str = "TYPO3Tests\\TestDataMapper\\Domain\\Model\\CustomDateTime";
const STRING_ENUM: &str = "TYPO3Tests\\TestDataMapper\\Domain\\Model\\Enum\\StringBackedEnum";
const INTEGER_ENUM: &str = "TYPO3Tests\\TestDataMapper\\Domain\\Model\\Enum\\IntegerBackedEnum";

const DATES: [&str; 4] = [
    "initializedDateTimeProperty",
    "initializedDateTimePropertyDate",
    "initializedDateTimePropertyDatetime",
    "initializedDateTimePropertyTime",
];

fn data_mapper_example() -> ClassSchema {
    let date = || Type::date_time().nullable();
    let schema = ClassSchema::entity("TYPO3Tests\\TestDataMapper\\Domain\\Model\\Example")
        .property(text("firstProperty"))
        .property(Property::new("secondProperty", Type::int()).default(0))
        .property(Property::new("thirdProperty", Type::float()).default(0.0))
        .property(Property::new("fourthProperty", Type::bool()).default(true))
        .property(Property::new("uninitializedStringProperty", Type::string()))
        .property(Property::new("uninitializedDateTimeProperty", date()))
        .property(Property::new(
            "uninitializedMandatoryDateTimeProperty",
            Type::date_time(),
        ));
    DATES
        .iter()
        .fold(schema, |schema, name| {
            schema.property(Property::new(name, date()).default(Value::Null))
        })
        .property(nullable("customDateTime", CUSTOM_DATE_TIME))
        .property(Property::untyped("unknownType").public())
        .property(Property::new("stringBackedEnum", Type::object(STRING_ENUM)).public())
        .property(nullable("nullableStringBackedEnum", STRING_ENUM).public())
        .property(Property::new("integerBackedEnum", Type::object(INTEGER_ENUM)).public())
        .property(nullable("nullableIntegerBackedEnum", INTEGER_ENUM).public())
}

/// Promoted constructor parameters are properties without default value.
fn constructor_promotion_example() -> ClassSchema {
    let date = || Type::date_time().nullable();
    let schema = ClassSchema::entity(
        "TYPO3Tests\\TestDataMapper\\Domain\\Model\\ConstructorPromotionExample",
    )
    .property(Property::new("uninitializedStringProperty", Type::string()).private())
    .property(Property::new("uninitializedDateTimeProperty", date()).private())
    .property(Property::new("uninitializedMandatoryDateTimeProperty", Type::date_time()).private())
    .property(Property::untyped("unknownType").public())
    .property(Property::new("stringBackedEnum", Type::object(STRING_ENUM)).public())
    .property(Property::new("integerBackedEnum", Type::object(INTEGER_ENUM)).public())
    .property(Property::new("firstProperty", Type::string()).private())
    .property(Property::new("secondProperty", Type::int()).private())
    .property(Property::new("thirdProperty", Type::float()).private())
    .property(Property::new("fourthProperty", Type::bool()).private());
    let custom: Types = Type::object(CUSTOM_DATE_TIME).nullable().into();
    DATES
        .iter()
        .fold(schema, |schema, name| {
            schema.property(Property::new(name, date()))
        })
        .property(Property::new("customDateTime", custom).private())
        .property(
            Property::new(
                "nullableStringBackedEnum",
                Type::object(STRING_ENUM).nullable(),
            )
            .public(),
        )
        .property(
            Property::new(
                "nullableIntegerBackedEnum",
                Type::object(INTEGER_ENUM).nullable(),
            )
            .public(),
        )
        .method(Method::new("initializeObject", |example, _| {
            example.write("firstProperty", "")?;
            example.write("secondProperty", 0)?;
            example.write("thirdProperty", 0.0)?;
            example.write("fourthProperty", true)?;
            for name in DATES.iter().chain(&[
                "customDateTime",
                "nullableStringBackedEnum",
                "nullableIntegerBackedEnum",
            ]) {
                example.write(name, Value::Null)?;
            }
            Ok(Value::Null)
        }))
}

pub fn test_data_mapper() -> Extension {
    Extension::new("test_data_mapper")
        .class(data_mapper_example())
        .class(constructor_promotion_example())
        .class(ClassSchema::entity(
            "TYPO3Tests\\TestDataMapper\\Domain\\Model\\TraversableDomainObjectExample",
        ))
        .date_time_class(CUSTOM_DATE_TIME)
        .enumeration(BackedEnum::new(STRING_ENUM, [("ONE", "One")]))
        .enumeration(BackedEnum::new(INTEGER_ENUM, [("ONE", 1)]))
}

pub fn test_startingpoint() -> Extension {
    Extension::new("test_startingpoint")
        .class(
            ClassSchema::entity("TYPO3Tests\\TestStartingpoint\\Domain\\Model\\Dummy")
                .property(text("title"))
                .accessors("title"),
        )
        .repository(RepositoryDefinition::new(
            "TYPO3Tests\\TestStartingpoint\\Domain\\Repository\\DummyRepository",
        ))
}

pub const JSON_VALUE: &str = "TYPO3Tests\\TestJsonFields\\Domain\\Type\\JsonValue";

struct JsonValue(Array);

impl Object for JsonValue {
    fn class_name(&self) -> &str {
        JSON_VALUE
    }

    fn properties(&self) -> Array {
        [("data", self.0.clone())].into_iter().collect()
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        json_encode(&self.0.clone().into(), 0)
    }
}

pub fn json_value(json: &Value) -> Result<Value> {
    let data = match typo3_datahandler::php::json_decode(json.as_str().unwrap_or_default()) {
        Some(Value::Array(data)) => data,
        _ => Array::new(),
    };
    Ok(Value::object(JsonValue(data)))
}

pub fn test_json_fields() -> Extension {
    let json = |name| Property::new(name, Type::string()).default("{}");
    let example = ClassSchema::entity("TYPO3Tests\\TestJsonFields\\Domain\\Model\\Example")
        .property(text("title"))
        .property(text("description"))
        .property(json("tcaJsonField"))
        .property(json("nativeJsonAsTextField"))
        .property(Property::new("typedJsonField", Type::object(JSON_VALUE)))
        .property(nullable("nullableTypedJsonField", JSON_VALUE))
        .method(Method::new("__construct", |example, _| {
            example.write("typedJsonField", json_value(&Value::Null)?)?;
            Ok(Value::Null)
        }))
        .accessors("tcaJsonField")
        .accessors("title")
        .accessors("description")
        .accessors("nativeJsonAsTextField")
        .accessors("typedJsonField")
        .accessors("nullableTypedJsonField");
    Extension::new("test_json_fields")
        .class(example)
        .core_type(JSON_VALUE, json_value)
        .repository(
            RepositoryDefinition::new(
                "TYPO3Tests\\TestJsonFields\\Domain\\Repository\\ExampleRepository",
            )
            .order_by("uid", SortDirection::Ascending),
        )
}

pub const COLUMN_MAP_FIXTURE: &str = "TYPO3\\CMS\\Extbase\\Tests\\Functional\\Persistence\\Generic\\Mapper\\Fixtures\\ColumnMapFactoryEntityFixture";

/// The classes next to the upstream mapper tests.
pub fn mapper_fixtures() -> Extension {
    const NAMESPACE: &str =
        "TYPO3\\CMS\\Extbase\\Tests\\Functional\\Persistence\\Generic\\Mapper\\Fixtures\\";
    let class = |name: &str| format!("{NAMESPACE}{name}");
    let (enumeration, core_type) = (
        class("ColumnMapFactoryEnumFixture"),
        class("ColumnMapFactoryTypeFixture"),
    );
    let cases = BackedEnum::new(
        &enumeration,
        [("Baby", 0), ("Teenager", 1), ("Adult", 2), ("Senior", 3)],
    );
    let property = |name: &str, of: Type| Property::new(name, of).public();
    let fixture = ClassSchema::entity(COLUMN_MAP_FIXTURE)
        .property(property("hasOne", Type::object(COLUMN_MAP_FIXTURE)))
        .property(nullable("nullableEnum", &enumeration).public())
        .property(
            property("nonNullableEnum", Type::object(&enumeration))
                .default(cases.case("Baby").unwrap()),
        )
        .property(nullable("nullableCoreType", &core_type).public())
        .property(property("nonNullableCoreType", Type::object(&core_type)))
        .property(nullable("nullableDateTime", "DateTime").public())
        .property(property(
            "hasOneViaIntermediateTable",
            Type::object(COLUMN_MAP_FIXTURE),
        ))
        .property(property(
            "hasAndBelongsToMany",
            Type::object_storage(COLUMN_MAP_FIXTURE),
        ))
        .property(property(
            "hasMany",
            Type::object_storage(COLUMN_MAP_FIXTURE),
        ))
        .property(property("hasManyStatic", Type::array()));
    let hydration = ClassSchema::entity(&class("HydrationFixtureEntity"))
        .method(Method::new("__construct", |_, _| {
            Err(Error::new(
                "RuntimeException",
                1680071490,
                "constructor called",
            ))
        }))
        .method(Method::new("initializeObject", |_, _| {
            Err(Error::new(
                "RuntimeException",
                1680071491,
                "initializeObject called",
            ))
        }));
    Extension::new("mapper_fixtures")
        .class(fixture)
        .class(hydration)
        .enumeration(cases)
        .core_type(&core_type, |value| Ok(value.clone()))
}
