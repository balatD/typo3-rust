//! The fixture extension `blog_example` of `sysext/extbase`, declared in Rust.

mod controllers;
mod models;

use typo3_extbase::Extension;
use typo3_extbase::domain_object::BackedEnum;
use typo3_extbase::persistence::{RepositoryDefinition, SortDirection};

/// The full name of a class of the extension.
macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3Tests\\BlogExample\\", $name)
    };
}
pub(crate) use class;

pub fn extension() -> Extension {
    let repository = |class| RepositoryDefinition::new(class);
    let salutation = BackedEnum::new(
        class!("Domain\\Model\\Enum\\Salutation"),
        [("NONE", ""), ("MR", "Mr."), ("MRS", "Mrs.")],
    );
    let age_group = BackedEnum::new(
        class!("Domain\\Model\\Enum\\AgeGroup"),
        [("Baby", 0), ("Teenager", 1), ("Adult", 2), ("Senior", 3)],
    );
    let content_type = BackedEnum::new(
        class!("Domain\\Model\\Enum\\ContentType"),
        [("TEXT", "text")],
    );
    let extension = Extension::new("blog_example")
        .repository(repository(class!(
            "Domain\\Repository\\AdministratorRepository"
        )))
        .repository(
            repository(class!("Domain\\Repository\\BlogRepository"))
                .order_by("crdate", SortDirection::Descending)
                .order_by("uid", SortDirection::Descending),
        )
        .repository(
            repository(class!("Domain\\Repository\\CategoryRepository"))
                .order_by("title", SortDirection::Ascending),
        )
        .repository(repository(class!(
            "Domain\\Repository\\DateExampleRepository"
        )))
        .repository(repository(class!(
            "Domain\\Repository\\DateTimeImmutableExampleRepository"
        )))
        .repository(
            repository(class!("Domain\\Repository\\PersonRepository"))
                .order_by("lastname", SortDirection::Ascending),
        )
        .repository(
            repository(class!("Domain\\Repository\\PostRepository"))
                .order_by("date", SortDirection::Descending),
        )
        .repository(repository(class!(
            "Domain\\Repository\\RegistryEntryRepository"
        )))
        .repository(
            repository(class!("Domain\\Repository\\RestrictedCommentRepository"))
                .order_by("date", SortDirection::Descending),
        )
        .repository(repository(class!(
            "Domain\\Repository\\TtContentRepository"
        )))
        .controller(controllers::BlogController)
        .controller(controllers::BlogPostEditingController)
        .controller(controllers::ContentController);
    models::schemas(&salutation)
        .into_iter()
        .fold(extension, Extension::class)
        .enumeration(salutation)
        .enumeration(age_group)
        .enumeration(content_type)
        .date_time_class(class!("Domain\\Model\\CustomDate"))
}
