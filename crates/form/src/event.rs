//! The events of the form framework. A listener gets the event of its type with
//! [`Extension::event_listener`](typo3_extbase::Extension::event_listener); fields with a setter
//! are read again afterwards.

use std::rc::Rc;

use typo3_extbase::event::Event;
use typo3_extbase::mvc::Request;
use typo3_php::{Array, Value};

use crate::class;
use crate::model::{FormDefinition, Renderable};
use crate::runtime::FormRuntime;
use crate::translation_frontend::Target;

macro_rules! events {
    ($($(#[$doc:meta])* $name:ident($class:literal) { $($(#[$field_doc:meta])* $field:ident: $type:ty,)* })*) => {
        $(
            $(#[$doc])*
            pub struct $name {
                $($(#[$field_doc])* pub $field: $type,)*
            }

            impl Event for $name {
                const CLASS: &'static str = class!($class);
            }
        )*
    };
}

events! {
    /// A form definition was read, before TypoScript changes it.
    AfterFormDefinitionLoadedEvent("Mvc\\Persistence\\Event\\AfterFormDefinitionLoadedEvent") {
        /// `setFormDefinition()`.
        form_definition: Array,
        persistence_identifier: String,
        cache_key: String,
    }
    /// The form is complete, before a request is bound to it.
    AfterFormIsBuiltEvent("Event\\AfterFormIsBuiltEvent") {
        /// A listener may replace the form.
        form: Rc<FormDefinition>,
    }
    /// A page or element got its options and children.
    BeforeRenderableIsAddedToFormEvent("Event\\BeforeRenderableIsAddedToFormEvent") {
        renderable: Rc<Renderable>,
    }
    /// The page to show is known, before the submitted values are validated.
    AfterCurrentPageIsResolvedEvent("Event\\AfterCurrentPageIsResolvedEvent") {
        /// A listener may choose another page; `None` runs the finishers.
        current_page: Option<Rc<Renderable>>,
        form_runtime: Rc<FormRuntime>,
        last_displayed_page: Option<Rc<Renderable>>,
        request: Rc<Request>,
    }
    /// For the submitted page and then for each of its elements.
    BeforeRenderableIsValidatedEvent("Event\\BeforeRenderableIsValidatedEvent") {
        /// A listener may change the submitted value.
        value: Value,
        form_runtime: Rc<FormRuntime>,
        renderable: Rc<Renderable>,
        request: Rc<Request>,
    }
    /// Before a mail is written, for example to the editor or the visitor.
    BeforeEmailFinisherInitializedEvent("Event\\BeforeEmailFinisherInitializedEvent") {
        runtime: Rc<FormRuntime>,
        /// `setOptions()`.
        options: Array,
    }
    /// Before the form and each of its renderables are rendered.
    BeforeRenderableIsRenderedEvent("Event\\BeforeRenderableIsRenderedEvent") {
        renderable: Target,
        form_runtime: Rc<FormRuntime>,
    }
}

/// A renderable is taken out of the form; the first listener that prevents it is the last one.
pub struct BeforeRenderableIsRemovedFromFormEvent {
    pub renderable: Rc<Renderable>,
    /// The renderable stays registered in the form.
    pub prevent_removal: bool,
}

impl Event for BeforeRenderableIsRemovedFromFormEvent {
    const CLASS: &'static str = class!("Event\\BeforeRenderableIsRemovedFromFormEvent");

    fn is_propagation_stopped(&self) -> bool {
        self.prevent_removal
    }
}

macro_rules! form_events {
    ($($(#[$doc:meta])* $name:ident)*) => {
        $(
            $(#[$doc])*
            pub struct $name {
                pub form_persistence_identifier: String,
                pub form: Array,
                pub request: Rc<Request>,
            }

            impl Event for $name {
                const CLASS: &'static str =
                    concat!("TYPO3\\CMS\\Form\\Event\\", stringify!($name));
            }
        )*
    };
}

form_events! {
    /// Listeners may change the identifier and the form.
    BeforeFormIsCreatedEvent
    /// Listeners may change the identifier and the copy.
    BeforeFormIsDuplicatedEvent
    /// Listeners may change the identifier and the form of the editor.
    BeforeFormIsSavedEvent
}

/// Before a form without references is deleted.
pub struct BeforeFormIsDeletedEvent {
    pub form_persistence_identifier: String,
    pub request: Rc<Request>,
    /// The form stays, and the user sees that it cannot be deleted.
    pub prevent_deletion: bool,
}

impl Event for BeforeFormIsDeletedEvent {
    const CLASS: &'static str = class!("Event\\BeforeFormIsDeletedEvent");

    fn is_propagation_stopped(&self) -> bool {
        self.prevent_deletion
    }
}
