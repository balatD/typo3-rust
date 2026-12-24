//! `Event`: what listeners of other extensions can change in the lists. The fields with a setter
//! are read again afterwards.

use std::rc::Rc;

use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::event::Event;
use typo3_extbase::mvc::Request;
use typo3_extbase::persistence::{Constraint, Query};
use typo3_php::Array;

use crate::class;

/// The groups the filter of the users offers.
pub struct AfterBackendGroupFilterListIsAssembledEvent {
    pub request: Rc<Request>,
    /// `backendGroups`: an empty string for no group, then the groups.
    pub backend_groups: Array,
}

impl Event for AfterBackendGroupFilterListIsAssembledEvent {
    const CLASS: &'static str = class!("Event\\AfterBackendGroupFilterListIsAssembledEvent");
}

pub struct AfterFilemountsListIsAssembledEvent {
    pub request: Rc<Request>,
    pub filemounts: Array,
}

impl Event for AfterFilemountsListIsAssembledEvent {
    const CLASS: &'static str = class!("Event\\AfterFilemountsListIsAssembledEvent");
}

/// Before the users are searched.
pub struct AfterBackendUserListConstraintsAssembledFromDemandEvent {
    pub demand: Rc<DomainObject>,
    pub query: Query,
    pub constraints: Vec<Constraint>,
}

impl Event for AfterBackendUserListConstraintsAssembledFromDemandEvent {
    const CLASS: &'static str =
        class!("Event\\AfterBackendUserListConstraintsAssembledFromDemandEvent");
}

/// Before the groups are searched.
pub struct AfterBackendGroupListConstraintsAssembledFromDemandEvent {
    pub demand: Rc<DomainObject>,
    pub query: Query,
    pub constraints: Vec<Constraint>,
}

impl Event for AfterBackendGroupListConstraintsAssembledFromDemandEvent {
    const CLASS: &'static str =
        class!("Event\\AfterBackendGroupListConstraintsAssembledFromDemandEvent");
}
