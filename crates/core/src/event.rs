//! The PSR-14 events that code below Extbase dispatches, with the listeners of the extensions.
//!
//! A listener that fails must not lead to access: `dispatch()` returns its error. Where a decision
//! is a plain `bool`, `decide()` answers with a refusal and keeps the error, with which the host
//! ends the request ([`Events::take_failure`]).

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

/// An event with its class name in PHP.
pub trait CoreEvent: Any {
    const CLASS: &'static str;

    /// `StoppableEventInterface`: the remaining listeners are not called.
    fn is_propagation_stopped(&self) -> bool {
        false
    }
}

/// Why a listener failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventError {
    Exception {
        class: String,
        code: i64,
        message: String,
    },
    Unsupported(String),
}

impl EventError {
    /// Class, code and message of the exception.
    pub fn into_exception(self) -> Result<(String, i64, String), String> {
        match self {
            Self::Exception {
                class,
                code,
                message,
            } => Ok((class, code, message)),
            Self::Unsupported(what) => Err(what),
        }
    }
}

impl fmt::Display for EventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exception {
                class,
                code,
                message,
            } => write!(f, "{class}: {message} ({code})"),
            Self::Unsupported(what) => write!(f, "not supported by the Rust port: {what}"),
        }
    }
}

pub type CoreListener = Rc<dyn Fn(&mut dyn Any) -> Result<(), EventError>>;

#[derive(Default)]
struct Dispatcher {
    listeners: HashMap<String, Vec<CoreListener>>,
    failure: RefCell<Option<EventError>>,
}

/// `EventDispatcher` with the listeners of an instance; clones share them.
#[derive(Clone, Default)]
pub struct Events(Rc<Dispatcher>);

impl Events {
    /// The listeners by event class, in the order they are called in.
    pub fn new(listeners: impl IntoIterator<Item = (String, CoreListener)>) -> Self {
        let mut dispatcher = Dispatcher::default();
        for (event, listener) in listeners {
            dispatcher
                .listeners
                .entry(event)
                .or_default()
                .push(listener);
        }
        Self(Rc::new(dispatcher))
    }

    /// The event after its listeners, `None` without any.
    pub fn dispatch<E: CoreEvent>(
        &self,
        event: impl FnOnce() -> E,
    ) -> Result<Option<E>, EventError> {
        let Some(listeners) = self.0.listeners.get(E::CLASS) else {
            return Ok(None);
        };
        let mut event = event();
        for listener in listeners {
            listener(&mut event)?;
            if event.is_propagation_stopped() {
                break;
            }
        }
        Ok(Some(event))
    }

    pub fn has_listeners(&self, event: &str) -> bool {
        self.0.listeners.contains_key(event)
    }

    /// `dispatch()` for a decision that cannot return an error: `refused` after a failure.
    pub fn decide<E: CoreEvent, T>(
        &self,
        event: impl FnOnce() -> E,
        refused: T,
        decision: impl FnOnce(Option<E>) -> T,
    ) -> T {
        match self.dispatch(event) {
            Ok(event) => decision(event),
            Err(error) => {
                self.report(error);
                refused
            }
        }
    }

    /// Ends the request with this error, whatever else it answers.
    pub fn report(&self, error: EventError) {
        self.0.failure.borrow_mut().get_or_insert(error);
    }

    /// The first error reported since the last call.
    pub fn take_failure(&self) -> Option<EventError> {
        self.0.failure.borrow_mut().take()
    }

    pub fn has_failure(&self) -> bool {
        self.0.failure.borrow().is_some()
    }
}

impl fmt::Debug for Events {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Events")
    }
}

/// The listeners belong to the instance, not to the value that carries them.
impl PartialEq for Events {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Events {}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Vote(Option<bool>, usize);

    impl CoreEvent for Vote {
        const CLASS: &'static str = "Vote";

        fn is_propagation_stopped(&self) -> bool {
            self.0.is_some()
        }
    }

    fn listener(run: impl Fn(&mut Vote) -> Result<(), EventError> + 'static) -> CoreListener {
        Rc::new(move |event| run(event.downcast_mut().unwrap()))
    }

    fn events(listeners: Vec<CoreListener>) -> Events {
        Events::new(listeners.into_iter().map(|run| ("Vote".to_string(), run)))
    }

    #[test]
    fn a_decision_ends_the_propagation() {
        let count = || {
            listener(|event| {
                event.1 += 1;
                Ok(())
            })
        };
        let refuse = listener(|event| {
            event.0 = Some(false);
            Ok(())
        });
        let events = events(vec![count(), refuse, count()]);
        let event = events.dispatch(|| Vote(None, 0)).unwrap().unwrap();
        assert_eq!((event.0, event.1), (Some(false), 1));
        assert!(
            Events::default()
                .dispatch(|| Vote(None, 0))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_failure_is_a_refusal_and_is_kept() {
        let grant = listener(|event| {
            event.1 += 1;
            Ok(())
        });
        let fail = listener(|_| Err(EventError::Unsupported("test".into())));
        let events = events(vec![grant, fail]);
        assert!(!events.decide(|| Vote(None, 0), false, |_| true));
        assert!(events.has_failure());
        assert_eq!(
            events.take_failure(),
            Some(EventError::Unsupported("test".into()))
        );
        assert_eq!(events.take_failure(), None);
    }
}
