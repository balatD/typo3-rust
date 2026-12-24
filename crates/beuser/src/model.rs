//! `Domain\Model` and `Domain\Dto`.

use std::rc::Rc;

use typo3_database::{Restriction, Restrictions};
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::persistence::ObjectStorage;
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Property, Type};
use typo3_extbase::{Extbase, Result};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::class;

pub const BACKEND_USER: &str = class!("Domain\\Model\\BackendUser");
pub const BACKEND_USER_GROUP: &str = class!("Domain\\Model\\BackendUserGroup");
pub const FILE_MOUNT: &str = class!("Domain\\Model\\FileMount");
pub const DEMAND: &str = class!("Domain\\Model\\Demand");
pub const GROUP_DEMAND: &str = class!("Domain\\Dto\\BackendUserGroup");

/// The properties of [`DEMAND`], in the order of `forUc()`.
const DEMAND_NUMBERS: [&str; 4] = ["userType", "status", "logins", "backendUserGroup"];

fn string(name: &str) -> Property {
    Property::new(name, Type::string()).default("")
}

fn boolean(name: &str) -> Property {
    Property::new(name, Type::bool()).default(false)
}

/// The constructor with `initializeObject()`, which creates the storage of a relation.
fn with_storage(schema: ClassSchema, property: &'static str) -> ClassSchema {
    schema
        .method(Method::new("__construct", |object, _| {
            object.call("initializeObject", Vec::new())
        }))
        .method(Method::new("initializeObject", move |object, _| {
            object.write(property, ObjectStorage::new().to_value())?;
            Ok(Value::Null)
        }))
}

/// The timestamp of a date property, `None` for null.
fn timestamp(object: &DomainObject, property: &str) -> Result<Option<i64>> {
    Ok(match object.read(property)? {
        Value::Object(date) => date
            .as_any()
            .and_then(|date| date.downcast_ref::<PhpDateTime>())
            .map(|date| date.get().timestamp),
        _ => None,
    })
}

/// `BackendUser::isActive()`.
pub(crate) fn is_active(user: &DomainObject) -> Result<bool> {
    if user.read("isDisabled")?.to_bool() {
        return Ok(false);
    }
    let now = user.extbase()?.services().now();
    let start = timestamp(user, "startDateAndTime")?;
    let end = timestamp(user, "endDateAndTime")?;
    Ok(start.is_none_or(|start| start <= now) && end.is_none_or(|end| end > now))
}

/// `PasswordReset::isEnabledForUser()`.
fn is_password_reset_enabled_for(extbase: &Extbase, uid: i64) -> Result<bool> {
    let services = extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    let access_time = services.globals().sim_access_time;
    let mut restrictions = Restrictions::default();
    for restriction in [
        Restriction::RootLevel {
            table_names: Vec::new(),
        },
        Restriction::Deleted,
        Restriction::StartTime { access_time },
        Restriction::EndTime { access_time },
        Restriction::Hidden,
    ] {
        restrictions.add(restriction);
    }
    let mut query = typo3_database::QueryBuilder::new(&connection, &tca, restrictions);
    query.select(&["uid"]).from("be_users", None);
    let mut conditions = Vec::new();
    for (field, value) in [
        ("username", ""),
        ("username", "_cli_"),
        ("password", ""),
        ("email", ""),
    ] {
        let value = query.create_named_parameter(value);
        conditions.push(query.expr().neq(field, value));
    }
    let variables = services.configuration_variables();
    if !variables
        .at(&["BE", "passwordResetForAdmins"])
        .is_some_and(Value::to_bool)
    {
        let value = query.create_named_parameter(0);
        conditions.push(query.expr().eq("admin", value));
    }
    let value = query.create_named_parameter(uid);
    conditions.push(query.expr().eq("uid", value));
    for condition in conditions {
        query.and_where(condition);
    }
    Ok(query.fetch_one()?.is_some())
}

fn is_currently_logged_in(user: &DomainObject) -> Result<bool> {
    let current = user.extbase()?.services().backend_user()?;
    Ok(user.uid() == Some(current.user_id().unwrap_or(0)))
}

/// `BackendUser::isPasswordResetEnabled()`.
pub(crate) fn is_password_reset_enabled(user: &DomainObject) -> Result<bool> {
    let extbase = user.extbase()?;
    if is_currently_logged_in(user)?
        || !is_password_reset_enabled_for(&extbase, user.uid().unwrap_or(0))?
    {
        return Ok(false);
    }
    let current = extbase.services().backend_user()?;
    let option = current
        .cached_ts_config()
        .and_then(|ts_config| ts_config.at(&["options.", "passwordReset"]).cloned())
        .filter(|option| !option.is_null());
    Ok(option.is_none_or(|option| option.to_bool()))
}

fn backend_user() -> ClassSchema {
    let date = |name: &str| Property::new(name, Type::date_time().nullable()).default(Value::Null);
    let schema = ClassSchema::entity(BACKEND_USER)
        .property(string("userName").validate("NotEmpty"))
        .property(Property::new(
            "backendUserGroups",
            Type::object_storage(BACKEND_USER_GROUP),
        ))
        .property(string("allowedLanguages"))
        .property(string("dbMountPoints"))
        .property(string("description"))
        .property(string("fileMountPoints"))
        .property(boolean("isAdministrator"))
        .property(boolean("isDisabled"))
        .property(date("startDateAndTime"))
        .property(date("endDateAndTime"))
        .property(string("email"))
        .property(string("realName"))
        .property(date("lastLoginDateAndTime"));
    let method = |name: &str, check: fn(&DomainObject) -> Result<bool>| {
        Method::new(name, move |user, _| Ok(check(user)?.into()))
    };
    let schema = with_storage(schema, "backendUserGroups")
        .method(method("isActive", is_active))
        .method(method("isCurrentlyLoggedIn", is_currently_logged_in))
        .method(method("isPasswordResetEnabled", is_password_reset_enabled));
    [
        "allowedLanguages",
        "dbMountPoints",
        "fileMountPoints",
        "backendUserGroups",
        "userName",
        "description",
        "isAdministrator",
        "isDisabled",
        "startDateAndTime",
        "endDateAndTime",
        "email",
        "realName",
        "lastLoginDateAndTime",
    ]
    .into_iter()
    .fold(schema, ClassSchema::accessors)
}

fn backend_user_group() -> ClassSchema {
    let schema = ClassSchema::entity(BACKEND_USER_GROUP)
        .property(string("title"))
        .property(string("description"))
        .property(boolean("hidden"))
        .property(Property::new("subGroups", Type::object_storage(BACKEND_USER_GROUP)).lazy());
    ["title", "description", "hidden", "subGroups"]
        .into_iter()
        .fold(with_storage(schema, "subGroups"), ClassSchema::accessors)
}

/// `FileMount::getStorage()`: what templates read of the storage.
fn storage(mount: &DomainObject) -> Result<Value> {
    let extbase = mount.extbase()?;
    let files = extbase.services().files()?;
    let fal = files.fal();
    let identifier = value_to_string(&mount.read("identifier")?)?;
    let storage =
        typo3_resource::storage_repository::find_by_combined_identifier(&fal, &identifier)?;
    Ok(storage.map_or(Value::Null, |storage| {
        let storage: Array = [
            ("uid", Value::Int(storage.uid())),
            ("name", storage.name().into()),
            ("configuration", storage.configuration().into()),
        ]
        .into_iter()
        .collect();
        storage.into()
    }))
}

fn file_mount() -> ClassSchema {
    let is = |name: &str, property: &'static str| {
        Method::new(name, move |mount, _| mount.read(property))
    };
    ClassSchema::entity(FILE_MOUNT)
        .property(string("title").validate("NotEmpty"))
        .property(string("description"))
        .property(string("identifier"))
        .property(boolean("hidden"))
        .property(boolean("readOnly"))
        .accessors("title")
        .accessors("description")
        .accessors("identifier")
        .method(is("isReadOnly", "readOnly"))
        .setter("readOnly", Type::bool())
        .method(is("isHidden", "hidden"))
        .setter("hidden", Type::bool())
        .method(Method::new("getPath", |mount, _| {
            let identifier = value_to_string(&mount.read("identifier")?)?;
            Ok(identifier.split(":/").nth(1).unwrap_or_default().into())
        }))
        .method(Method::new("getStorage", |mount, _| storage(mount)))
}

fn demand() -> ClassSchema {
    let schema = ClassSchema::plain(DEMAND)
        .property(string("userName"))
        .accessors("userName");
    DEMAND_NUMBERS.into_iter().fold(schema, |schema, name| {
        schema
            .property(Property::new(name, Type::int()).default(0))
            .accessors(name)
    })
}

fn group_demand() -> ClassSchema {
    ClassSchema::plain(GROUP_DEMAND)
        .property(string("title"))
        .method(
            Method::new("__construct", |demand, arguments| {
                demand.write("title", arguments[0].clone())?;
                Ok(Value::Null)
            })
            .parameter(Parameter::new("title", Type::string()).default("")),
        )
        .getter("title")
}

pub(crate) fn classes() -> [ClassSchema; 5] {
    [
        backend_user(),
        backend_user_group(),
        file_mount(),
        demand(),
        group_demand(),
    ]
}

/// `Demand::fromUc()`.
pub(crate) fn demand_from_uc(extbase: &Extbase, uc: &Array) -> Result<Rc<DomainObject>> {
    let demand = extbase.create(DEMAND, Vec::new())?;
    demand.write("userName", text(uc, "userName")?)?;
    for name in DEMAND_NUMBERS {
        demand.write(name, uc.at(&[name]).map_or(0, to_int))?;
    }
    Ok(demand)
}

/// `Demand::forUc()`.
pub(crate) fn demand_for_uc(demand: &DomainObject) -> Result<Array> {
    ["userName"]
        .into_iter()
        .chain(DEMAND_NUMBERS)
        .map(|name| Ok((name, demand.read(name)?)))
        .collect()
}

/// `BackendUserGroup::fromUc()` of the DTO.
pub(crate) fn group_demand_from_uc(extbase: &Extbase, uc: &Array) -> Result<Rc<DomainObject>> {
    extbase.create(GROUP_DEMAND, vec![text(uc, "title")?.into()])
}

/// `(string)($array[$name] ?? '')`.
pub(crate) fn text(array: &Array, name: &str) -> Result<String> {
    Ok(array
        .at(&[name])
        .map_or(Ok(String::new()), value_to_string)?)
}
