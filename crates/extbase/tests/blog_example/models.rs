//! The models, property by property and method by method as in `Classes/Domain/Model/`.

use typo3_extbase::Result;
use typo3_extbase::domain::FILE_REFERENCE;
use typo3_extbase::domain_object::{BackedEnum, DomainObject, string};
use typo3_extbase::persistence::{LazyLoadingProxy, ObjectStorage};
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Property, Type, Types};
use typo3_php::Value;

use super::class;

const ADMINISTRATOR: &str = class!("Domain\\Model\\Administrator");
const BLOG: &str = class!("Domain\\Model\\Blog");
const CATEGORY: &str = class!("Domain\\Model\\Category");
const COMMENT: &str = class!("Domain\\Model\\Comment");
const CUSTOM_DATE: &str = class!("Domain\\Model\\CustomDate");
const FRONTEND_USER_GROUP: &str = class!("Domain\\Model\\FrontendUserGroup");
const INFO: &str = class!("Domain\\Model\\Info");
const PERSON: &str = class!("Domain\\Model\\Person");
const POST: &str = class!("Domain\\Model\\Post");
const TAG: &str = class!("Domain\\Model\\Tag");
const CONTENT_TYPE: &str = class!("Domain\\Model\\Enum\\ContentType");
const AGE_GROUP: &str = class!("Domain\\Model\\Enum\\AgeGroup");
const SALUTATION: &str = class!("Domain\\Model\\Enum\\Salutation");
const COUNTRY: &str = "TYPO3\\CMS\\Core\\Country\\Country";

pub fn schemas(salutation: &BackedEnum) -> Vec<ClassSchema> {
    vec![
        administrator(),
        blog(),
        category(),
        comment(),
        date_example(),
        date_time_immutable_example(),
        frontend_user_group(),
        ClassSchema::entity(INFO)
            .property(text("name"))
            .accessors("name")
            .method(to_string(|info| string(&info.read("name")?))),
        ClassSchema::entity(class!("Domain\\Model\\NoTcaEntity"))
            .property(text("title"))
            .setter("title", Type::string()),
        person(salutation),
        post(),
        ClassSchema::value_object(class!("Domain\\Model\\RegistryEntry"))
            .property(text("name"))
            .accessors("name"),
        restricted_comment(),
        ClassSchema::value_object(TAG)
            .property(text("name"))
            .getter("name")
            .method(
                Method::new("__construct", |tag, arguments| {
                    tag.write("name", arguments[0].clone())?;
                    Ok(Value::Null)
                })
                .parameter(Parameter::new("name", Type::string()).default("")),
            )
            .method(to_string(|tag| string(&tag.read("name")?))),
        tt_content(),
        ClassSchema::entity(class!("Domain\\Model\\TtContentWithCType"))
            .property(text("header"))
            .property(
                Property::new(
                    "ctype",
                    Types::union([Type::string(), Type::object(CONTENT_TYPE)]),
                )
                .default(""),
            )
            .accessors("header")
            .accessors("ctype"),
        ClassSchema::entity(class!("Domain\\Model\\UntypedPropertyExample"))
            .property(Property::untyped("untyped"))
            .getter("untyped")
            .method(
                Method::new("setUntyped", |object, arguments| {
                    object.write("untyped", arguments[0].clone())?;
                    Ok(Value::Null)
                })
                .parameter(Parameter::untyped("untyped")),
            ),
    ]
}

/// `protected string $name = '';`
fn text(name: &str) -> Property {
    Property::new(name, Type::string()).default("")
}

/// `protected ?Class $name = null;`
fn nullable(name: &str, class: &str) -> Property {
    Property::new(name, Type::object(class).nullable()).default(Value::Null)
}

fn storage(name: &str, class: &str) -> Property {
    Property::new(name, Type::object_storage(class))
}

/// A method giving each of the properties a new `ObjectStorage`.
fn create_storages(name: &str, properties: &'static [&'static str]) -> Method {
    Method::new(name, move |object, _| {
        write_storages(object, properties)?;
        Ok(Value::Null)
    })
}

fn write_storages(object: &DomainObject, properties: &[&str]) -> Result<()> {
    for property in properties {
        object.write(property, ObjectStorage::new().to_value())?;
    }
    Ok(())
}

fn to_string(body: impl Fn(&DomainObject) -> Result<Vec<u8>> + 'static) -> Method {
    Method::new("__toString", move |object, _| Ok(body(object)?.into()))
}

/// `$this->$property->removeAll(clone $this->$property)`.
fn remove_all(name: &str, property: &'static str) -> Method {
    Method::new(name, move |object, _| {
        let storage = ObjectStorage::expect(&object.read(property)?)?;
        storage.remove_all(&storage.duplicate())?;
        Ok(Value::Null)
    })
}

fn date(value: &Value) -> Result<Vec<u8>> {
    match value {
        Value::Object(date) => string(&date.call_method("format", vec!["Y-m-d".into()])?),
        _ => Ok(Vec::new()),
    }
}

fn administrator() -> ClassSchema {
    const STORAGES: &[&str] = &["usergroup", "image"];
    let texts = |schema: ClassSchema, names: &[&str]| {
        names
            .iter()
            .fold(schema, |s, name| s.property(text(name)).accessors(name))
    };
    let schema = texts(
        ClassSchema::entity(ADMINISTRATOR),
        &["username", "password"],
    )
    .property(storage("usergroup", FRONTEND_USER_GROUP));
    texts(
        schema,
        &[
            "name",
            "firstName",
            "middleName",
            "lastName",
            "address",
            "telephone",
            "fax",
            "email",
            "title",
            "zip",
            "city",
            "country",
            "www",
            "company",
        ],
    )
    .property(storage("image", FILE_REFERENCE))
    .property(Property::new("lastlogin", Type::date_time().nullable()))
    .method(
        Method::new("__construct", |administrator, arguments| {
            administrator.write("username", arguments[0].clone())?;
            administrator.write("password", arguments[1].clone())?;
            administrator.call("initializeObject", Vec::new())
        })
        .parameter(Parameter::new("username", Type::string()).default(""))
        .parameter(Parameter::new("password", Type::string()).default("")),
    )
    .method(create_storages("initializeObject", STORAGES))
    .accessors("usergroup")
    .adder(
        "addUsergroup",
        "usergroup",
        Parameter::new("usergroup", Type::object(FRONTEND_USER_GROUP)),
    )
    .remover(
        "removeUsergroup",
        "usergroup",
        Parameter::new("usergroup", Type::object(FRONTEND_USER_GROUP)),
    )
    .accessors("image")
    .getter("lastlogin")
    .setter("lastlogin", Type::date_time())
}

fn blog() -> ClassSchema {
    let post = |name| Parameter::new(name, Type::object(POST));
    let category = || Parameter::new("category", Type::object(CATEGORY));
    ClassSchema::entity(BLOG)
        .property(text("title").validate("NotEmpty").validate_with(
            "StringLength",
            [("minimum", 1.into()), ("maximum", 80.into())],
        ))
        .property(Property::new("subtitle", Type::string().nullable()).default(Value::Null))
        .property(text("description").validate_with(
            "StringLength",
            [("minimum", 1.into()), ("maximum", 150.into())],
        ))
        .property(storage("logo", FILE_REFERENCE))
        .property(storage("posts", POST).lazy().cascade_remove())
        .property(storage("categories", CATEGORY))
        .property(
            Property::new("administrator", Type::lazy(ADMINISTRATOR))
                .default(Value::Null)
                .lazy(),
        )
        .property(text("draftNote"))
        .property(text("editToken").private())
        .method(create_storages(
            "__construct",
            &["posts", "categories", "logo"],
        ))
        .accessors("title")
        .accessors("subtitle")
        .accessors("description")
        .accessors("logo")
        .accessors("categories")
        .accessors("draftNote")
        .accessors("editToken")
        .getter("posts")
        .adder("addPost", "posts", post("post"))
        .remover("removePost", "posts", post("postToRemove"))
        .method(create_storages("removeAllPosts", &["posts"]))
        .adder("addCategory", "categories", category())
        .remover("removeCategory", "categories", category())
        .getter("administrator")
        .setter("administrator", Type::object(ADMINISTRATOR))
}

fn category() -> ClassSchema {
    ClassSchema::entity(CATEGORY)
        .property(text("title").validate("NotEmpty"))
        .property(text("description"))
        .property(
            Property::new("parent", Type::lazy(CATEGORY))
                .default(Value::Null)
                .lazy(),
        )
        .accessors("title")
        .accessors("description")
        .method(Method::new("getParent", |category, _| {
            LazyLoadingProxy::resolve(category.read("parent")?)
        }))
        .setter("parent", Type::object(CATEGORY))
}

fn comment() -> ClassSchema {
    ClassSchema::entity(COMMENT)
        .property(Property::new("date", Type::date_time()))
        .property(text("author").validate("NotEmpty"))
        .property(text("email").validate("EmailAddress"))
        .property(text("content").validate_with("StringLength", [("maximum", 500.into())]))
        .method(Method::new("__construct", |comment, _| {
            comment.write("date", comment.extbase()?.now())?;
            Ok(Value::Null)
        }))
        .accessors("date")
        .accessors("author")
        .accessors("email")
        .accessors("content")
        .method(to_string(|comment| {
            Ok([
                &string(&comment.read("author")?)?[..],
                b" (",
                &string(&comment.read("email")?)?,
                b") said on ",
                &date(&comment.read("date")?)?,
                b":\n",
                &string(&comment.read("content")?)?,
                b"\n",
            ]
            .concat())
        }))
}

fn date_example() -> ClassSchema {
    ClassSchema::entity(class!("Domain\\Model\\DateExample"))
        .property(nullable("datetimeText", "DateTime"))
        .property(nullable("datetimeInt", "DateTime"))
        .property(nullable("datetimeDatetime", "DateTime"))
        .property(nullable("customDate", CUSTOM_DATE).documented(Type::object(CUSTOM_DATE)))
        .getter("datetimeText")
        .setter("datetimeText", Type::date_time())
        .accessors("datetimeInt")
        .accessors("datetimeDatetime")
        .getter("customDate")
        .setter("customDate", Type::object(CUSTOM_DATE))
}

fn date_time_immutable_example() -> ClassSchema {
    [
        "datetimeImmutableText",
        "datetimeImmutableInt",
        "datetimeImmutableDatetime",
    ]
    .iter()
    .fold(
        ClassSchema::entity(class!("Domain\\Model\\DateTimeImmutableExample"))
            .property(Property::new("_publicTransientValue", Type::string()).public())
            .property(Property::new("privateTransientValue", Type::string()).private()),
        |schema, name| {
            schema
                .property(nullable(name, "DateTimeImmutable"))
                .getter(name)
                .setter(name, Type::object("DateTimeImmutable"))
        },
    )
}

fn frontend_user_group() -> ClassSchema {
    let subgroup = || Parameter::new("subgroup", Type::object(FRONTEND_USER_GROUP));
    ClassSchema::entity(FRONTEND_USER_GROUP)
        .property(text("title"))
        .property(text("description"))
        .property(storage("subgroup", FRONTEND_USER_GROUP))
        .method(
            Method::new("__construct", |group, arguments| {
                group.call("setTitle", vec![arguments[0].clone()])?;
                write_storages(group, &["subgroup"])?;
                Ok(Value::Null)
            })
            .parameter(Parameter::new("title", Type::string()).default("")),
        )
        .accessors("title")
        .accessors("description")
        .accessors("subgroup")
        .adder("addSubgroup", "subgroup", subgroup())
        .remover("removeSubgroup", "subgroup", subgroup())
}

fn person(salutation: &BackedEnum) -> ClassSchema {
    let tag = || Parameter::new("tag", Type::object(TAG));
    let none = salutation.case("NONE").expect("a case of the enum");
    ClassSchema::entity(PERSON)
        .property(text("firstname"))
        .property(text("lastname"))
        .property(text("email"))
        .property(nullable("country", COUNTRY))
        .property(Property::new("salutation", Type::object(SALUTATION)).default(none))
        .property(nullable("ageGroup", AGE_GROUP))
        .property(Property::new("age", Type::int().nullable()).default(Value::Null))
        .property(storage("tags", TAG))
        .property(storage("tagsSpecial", TAG))
        .method(
            Method::new("__construct", |person, arguments| {
                for (setter, value) in ["setFirstname", "setLastname", "setEmail"]
                    .iter()
                    .zip(arguments)
                {
                    person.call(setter, vec![value.clone()])?;
                }
                write_storages(person, &["tags", "tagsSpecial"])?;
                Ok(Value::Null)
            })
            .parameter(Parameter::new("firstname", Type::string()).default(""))
            .parameter(Parameter::new("lastname", Type::string()).default(""))
            .parameter(Parameter::new("email", Type::string()).default("")),
        )
        .accessors("firstname")
        .accessors("lastname")
        .method(Method::new("getFullName", |person, _| {
            let first = string(&person.read("firstname")?)?;
            let last = string(&person.read("lastname")?)?;
            Ok([&first[..], b" ", &last].concat().into())
        }))
        .accessors("email")
        .accessors("salutation")
        .accessors("ageGroup")
        .accessors("age")
        .accessors("tags")
        .adder("addTag", "tags", tag())
        .remover("removeTag", "tags", tag())
        .accessors("tagsSpecial")
        .adder("addTagSpecial", "tagsSpecial", tag())
        .remover("removeTagSpecial", "tagsSpecial", tag())
        .accessors("country")
}

fn post() -> ClassSchema {
    let object = |name, class| Parameter::new(name, Type::object(class));
    ClassSchema::entity(POST)
        .property(nullable("blog", BLOG))
        .property(text("title").validate_with(
            "StringLength",
            [("minimum", 3.into()), ("maximum", 50.into())],
        ))
        .property(Property::new("date", Type::date_time()))
        .property(nullable("archiveDate", "DateTime"))
        .property(nullable("author", PERSON))
        .property(nullable("secondAuthor", PERSON))
        .property(nullable("reviewer", PERSON))
        .property(text("content").validate_with("StringLength", [("minimum", 3.into())]))
        .property(storage("tags", TAG))
        .property(storage("categories", CATEGORY))
        .property(storage("comments", COMMENT).lazy().cascade_remove())
        .property(storage("relatedPosts", POST).lazy())
        .property(nullable("additionalName", INFO))
        .property(nullable("additionalInfo", INFO))
        .property(storage("additionalComments", COMMENT).lazy())
        .method(Method::new("__construct", |post, _| {
            write_storages(
                post,
                &[
                    "tags",
                    "categories",
                    "comments",
                    "relatedPosts",
                    "additionalComments",
                ],
            )?;
            post.write("date", post.extbase()?.now())?;
            Ok(Value::Null)
        }))
        .getter("blog")
        .setter("blog", Type::object(BLOG))
        .accessors("title")
        .accessors("date")
        .accessors("archiveDate")
        .setter("tags", Type::object_storage(TAG))
        .adder("addTag", "tags", object("tag", TAG))
        .remover("removeTag", "tags", object("tag", TAG))
        .method(create_storages("removeAllTags", &["tags"]))
        .method(Method::new("getTags", |post, _| {
            Ok(ObjectStorage::expect(&post.read("tags")?)?
                .duplicate()
                .to_value())
        }))
        .adder("addCategory", "categories", object("category", CATEGORY))
        .accessors("categories")
        .remover("removeCategory", "categories", object("category", CATEGORY))
        .accessors("author")
        .accessors("secondAuthor")
        .accessors("reviewer")
        .getter("content")
        .method(
            Method::new("setContent", |post, arguments| {
                post.write("content", arguments[0].clone())?;
                Ok(Value::Null)
            })
            .parameter(Parameter::untyped("content").documented(Type::string())),
        )
        .accessors("comments")
        .adder("addComment", "comments", object("comment", COMMENT))
        .remover(
            "removeComment",
            "comments",
            object("commentToDelete", COMMENT),
        )
        .method(remove_all("removeAllComments", "comments"))
        .accessors("relatedPosts")
        .adder("addRelatedPost", "relatedPosts", object("post", POST))
        .method(remove_all("removeAllRelatedPosts", "relatedPosts"))
        .getter("additionalName")
        .setter("additionalName", Type::object(INFO))
        .getter("additionalInfo")
        .setter("additionalInfo", Type::object(INFO))
        .accessors("additionalComments")
        .adder(
            "addAdditionalComment",
            "additionalComments",
            object("comment", COMMENT),
        )
        .method(remove_all(
            "removeAllAdditionalComments",
            "additionalComments",
        ))
        .remover(
            "removeAdditionalComment",
            "additionalComments",
            object("comment", COMMENT),
        )
        .method(to_string(|post| {
            let author = match DomainObject::from_value(&post.read("author")?) {
                Some(author) => string(&author.call("getFullName", Vec::new())?)?,
                None => {
                    return Err(typo3_extbase::Error::new(
                        "Error",
                        0,
                        "Call to a member function getFullName() on null",
                    ));
                }
            };
            let content = string(&post.read("content")?)?;
            if content.len() > 70 {
                return Err(typo3_extbase::Error::unsupported("wordwrap()"));
            }
            let mut tags = Vec::new();
            for tag in ObjectStorage::expect(&post.read("tags")?)?.to_vec()? {
                tags.push(string(&tag)?);
            }
            Ok([
                &string(&post.read("title")?)?[..],
                b"\n written on ",
                &date(&post.read("date")?)?,
                b"\n by ",
                &author,
                b"\n",
                &content,
                b"\n",
                &tags.join(&b", "[..]),
            ]
            .concat())
        }))
}

fn restricted_comment() -> ClassSchema {
    ClassSchema::entity(class!("Domain\\Model\\RestrictedComment"))
        .property(text("content").validate_with("StringLength", [("maximum", 500.into())]))
        .property(text("customfegroup"))
        .property(Property::new("customhidden", Type::bool()).default(false))
        .property(nullable("customstarttime", "DateTime"))
        .property(nullable("customendtime", "DateTime"))
        .accessors("content")
        .accessors("customfegroup")
        .accessors("customhidden")
        .accessors("customstarttime")
        .accessors("customendtime")
}

fn tt_content() -> ClassSchema {
    let category = || Parameter::new("category", Type::object(CATEGORY));
    ClassSchema::entity(class!("Domain\\Model\\TtContent"))
        .property(text("header"))
        .property(storage("image", FILE_REFERENCE).lazy())
        .property(storage("categories", CATEGORY))
        .method(create_storages("__construct", &["image", "categories"]))
        .accessors("header")
        .accessors("image")
        .adder("addCategory", "categories", category())
        .accessors("categories")
        .remover("removeCategory", "categories", category())
        .method(to_string(|content| string(&content.read("header")?)))
}
