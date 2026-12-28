//! The event listeners of an extension, as `typo3-rust convert` finds them in its PHP code.

use std::fmt;

/// Events that can refuse something, hide records, or change permissions, logins, queries, or who
/// gets a file or a cached page.
pub const ACCESS_EVENTS: [&str; 69] = [
    "TYPO3\\CMS\\Backend\\Controller\\Event\\AfterFileStorageTreeItemsPreparedEvent",
    "TYPO3\\CMS\\Backend\\Controller\\Event\\AfterPageTreeItemsPreparedEvent",
    "TYPO3\\CMS\\Backend\\Controller\\Event\\ModifyAllowedItemsEvent",
    "TYPO3\\CMS\\Backend\\RecordList\\Event\\BeforeRecordDownloadIsExecutedEvent",
    "TYPO3\\CMS\\Core\\TypoScript\\IncludeTree\\Event\\BeforeLoadedPageTsConfigEvent",
    "TYPO3\\CMS\\Core\\TypoScript\\IncludeTree\\Event\\BeforeLoadedUserTsConfigEvent",
    "TYPO3\\CMS\\Core\\TypoScript\\IncludeTree\\Event\\ModifyLoadedPageTsConfigEvent",
    "TYPO3\\CMS\\Frontend\\ContentObject\\Event\\ModifyRecordsAfterFetchingContentEvent",
    "TYPO3\\CMS\\Frontend\\Event\\FilterMenuItemsEvent",
    "TYPO3\\CMS\\Backend\\Authentication\\Event\\SwitchUserEvent",
    "TYPO3\\CMS\\Backend\\ElementBrowser\\Event\\IsFileSelectableEvent",
    "TYPO3\\CMS\\Backend\\Form\\Event\\ModifyEditFormUserAccessEvent",
    "TYPO3\\CMS\\Backend\\Module\\BeforeModuleCreationEvent",
    "TYPO3\\CMS\\Backend\\Search\\Event\\BeforeSearchInDatabaseRecordProviderEvent",
    "TYPO3\\CMS\\Backend\\Search\\Event\\ModifyConstraintsForLiveSearchEvent",
    "TYPO3\\CMS\\Backend\\Search\\Event\\ModifyQueryForLiveSearchEvent",
    "TYPO3\\CMS\\Backend\\Security\\SudoMode\\Event\\SudoModeRequiredEvent",
    "TYPO3\\CMS\\Backend\\Security\\SudoMode\\Event\\SudoModeVerifyEvent",
    "TYPO3\\CMS\\Backend\\Tree\\Repository\\BeforePageTreeIsFilteredEvent",
    "TYPO3\\CMS\\Backend\\View\\Event\\ModifyDatabaseQueryForContentEvent",
    "TYPO3\\CMS\\Backend\\View\\Event\\ModifyDatabaseQueryForRecordListingEvent",
    "TYPO3\\CMS\\Beuser\\Event\\AfterBackendGroupListConstraintsAssembledFromDemandEvent",
    "TYPO3\\CMS\\Beuser\\Event\\AfterBackendUserListConstraintsAssembledFromDemandEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\AfterGroupsResolvedEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\AfterUserLoggedInEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\BeforeRequestTokenProcessedEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\BeforeUserLogoutEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\LoginAttemptFailedEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\MfaVerificationFailedEvent",
    "TYPO3\\CMS\\Core\\Domain\\Access\\RecordAccessGrantedEvent",
    "TYPO3\\CMS\\Core\\Domain\\Event\\BeforePageIsRetrievedEvent",
    "TYPO3\\CMS\\Core\\Domain\\Event\\ModifyDefaultConstraintsForDatabaseQueryEvent",
    "TYPO3\\CMS\\Core\\PasswordPolicy\\Event\\EnrichPasswordValidationContextDataEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\AfterFileAddedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\AfterResourceStorageInitializationEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileAddedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileContentsSetEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileCopiedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileCreatedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileDeletedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileMovedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileRenamedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileReplacedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderAddedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderCopiedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderDeletedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderMovedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderRenamedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\GeneratePublicUrlForResourceEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\ModifyFileDumpEvent",
    "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Event\\PolicyMutatedEvent",
    "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Event\\PolicyPreparedEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionAuthorizationDeniedEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionCallEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionRateLimitResponseEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyQueryBeforeFetchingObjectCountEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyQueryBeforeFetchingObjectDataEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyResultAfterFetchingObjectCountEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyResultAfterFetchingObjectDataEvent",
    "TYPO3\\CMS\\FrontendLogin\\Event\\ModifyRedirectUrlValidationResultEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeFormIsDeletedEvent",
    "TYPO3\\CMS\\Frontend\\Authentication\\ModifyResolvedFrontendGroupsEvent",
    "TYPO3\\CMS\\Frontend\\Event\\AfterPageAndLanguageIsResolvedEvent",
    "TYPO3\\CMS\\Frontend\\Event\\AfterPageWithRootLineIsResolvedEvent",
    "TYPO3\\CMS\\Frontend\\Event\\BeforePageCacheIdentifierIsHashedEvent",
    "TYPO3\\CMS\\Frontend\\Event\\BeforePageIsResolvedEvent",
    "TYPO3\\CMS\\Frontend\\Event\\ShouldUseCachedPageDataIfAvailableEvent",
    "TYPO3\\CMS\\IndexedSearch\\Event\\BeforeFinalSearchQueryIsExecutedEvent",
    "TYPO3\\CMS\\Lowlevel\\Event\\ModifyBlindedConfigurationOptionsEvent",
];

/// Events the Rust code dispatches to listeners of extensions (`Extension::event_listener()` for
/// those of Extbase, flex forms, forms, mails, beuser and felogin, `Extension::core_event_listener()` for all others).
pub const DISPATCHED_EVENTS: [&str; 125] = [
    "TYPO3\\CMS\\Backend\\Authentication\\Event\\PasswordHasBeenResetEvent",
    "TYPO3\\CMS\\Backend\\Authentication\\Event\\SwitchUserEvent",
    "TYPO3\\CMS\\Backend\\Controller\\Event\\AfterFileStorageTreeItemsPreparedEvent",
    "TYPO3\\CMS\\Backend\\Controller\\Event\\AfterPageTreeItemsPreparedEvent",
    "TYPO3\\CMS\\Backend\\Controller\\Event\\ModifyAllowedItemsEvent",
    "TYPO3\\CMS\\Backend\\ElementBrowser\\Event\\IsFileSelectableEvent",
    "TYPO3\\CMS\\Backend\\Form\\Event\\ModifyEditFormUserAccessEvent",
    "TYPO3\\CMS\\Backend\\Module\\BeforeModuleCreationEvent",
    "TYPO3\\CMS\\Backend\\RecordList\\Event\\AfterRecordListRowPreparedEvent",
    "TYPO3\\CMS\\Backend\\RecordList\\Event\\BeforeRecordDownloadIsExecutedEvent",
    "TYPO3\\CMS\\Backend\\RecordList\\Event\\BeforeRecordDownloadPresetsAreDisplayedEvent",
    "TYPO3\\CMS\\Backend\\RecordList\\Event\\ModifyRecordListRecordActionsEvent",
    "TYPO3\\CMS\\Backend\\RecordList\\Event\\ModifyRecordListTableActionsEvent",
    "TYPO3\\CMS\\Backend\\Search\\Event\\BeforeLiveSearchFormIsBuiltEvent",
    "TYPO3\\CMS\\Backend\\Search\\Event\\BeforeSearchInDatabaseRecordProviderEvent",
    "TYPO3\\CMS\\Backend\\Search\\Event\\ModifyConstraintsForLiveSearchEvent",
    "TYPO3\\CMS\\Backend\\Search\\Event\\ModifyQueryForLiveSearchEvent",
    "TYPO3\\CMS\\Backend\\Search\\Event\\ModifyResultItemInLiveSearchEvent",
    "TYPO3\\CMS\\Backend\\Security\\SudoMode\\Event\\SudoModeRequiredEvent",
    "TYPO3\\CMS\\Backend\\Security\\SudoMode\\Event\\SudoModeVerifyEvent",
    "TYPO3\\CMS\\Backend\\Tree\\Repository\\BeforePageTreeIsFilteredEvent",
    "TYPO3\\CMS\\Backend\\View\\Event\\ModifyDatabaseQueryForContentEvent",
    "TYPO3\\CMS\\Backend\\View\\Event\\ModifyDatabaseQueryForRecordListingEvent",
    "TYPO3\\CMS\\Beuser\\Event\\AfterBackendGroupFilterListIsAssembledEvent",
    "TYPO3\\CMS\\Beuser\\Event\\AfterBackendGroupListConstraintsAssembledFromDemandEvent",
    "TYPO3\\CMS\\Beuser\\Event\\AfterBackendUserListConstraintsAssembledFromDemandEvent",
    "TYPO3\\CMS\\Beuser\\Event\\AfterFilemountsListIsAssembledEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\AfterGroupsResolvedEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\AfterUserLoggedInEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\BeforeRequestTokenProcessedEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\BeforeUserLogoutEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\LoginAttemptFailedEvent",
    "TYPO3\\CMS\\Core\\Authentication\\Event\\MfaVerificationFailedEvent",
    "TYPO3\\CMS\\Core\\Configuration\\Event\\AfterFlexFormDataStructureIdentifierInitializedEvent",
    "TYPO3\\CMS\\Core\\Configuration\\Event\\AfterFlexFormDataStructureParsedEvent",
    "TYPO3\\CMS\\Core\\Domain\\Access\\RecordAccessGrantedEvent",
    "TYPO3\\CMS\\Core\\Domain\\Event\\BeforePageIsRetrievedEvent",
    "TYPO3\\CMS\\Core\\Domain\\Event\\ModifyDefaultConstraintsForDatabaseQueryEvent",
    "TYPO3\\CMS\\Core\\Mail\\Event\\AfterMailerSentMessageEvent",
    "TYPO3\\CMS\\Core\\Mail\\Event\\BeforeMailerSentMessageEvent",
    "TYPO3\\CMS\\Core\\PasswordPolicy\\Event\\EnrichPasswordValidationContextDataEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\AfterFileAddedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\AfterResourceStorageInitializationEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileAddedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileContentsSetEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileCopiedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileCreatedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileDeletedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileMovedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileRenamedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFileReplacedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderAddedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderCopiedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderDeletedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderMovedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\BeforeFolderRenamedEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\GeneratePublicUrlForResourceEvent",
    "TYPO3\\CMS\\Core\\Resource\\Event\\ModifyFileDumpEvent",
    "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Event\\InvestigateMutationsEvent",
    "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Event\\PolicyMutatedEvent",
    "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Event\\PolicyPreparedEvent",
    "TYPO3\\CMS\\Core\\TypoScript\\IncludeTree\\Event\\BeforeLoadedPageTsConfigEvent",
    "TYPO3\\CMS\\Core\\TypoScript\\IncludeTree\\Event\\BeforeLoadedUserTsConfigEvent",
    "TYPO3\\CMS\\Core\\TypoScript\\IncludeTree\\Event\\ModifyLoadedPageTsConfigEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Configuration\\BeforeFlexFormConfigurationOverrideEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Mvc\\AfterRequestDispatchedEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionAuthorizationDeniedEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionCallEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionRateLimitResponseEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\AfterObjectThawedEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\EntityAddedToPersistenceEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\EntityFinalizedAfterPersistenceEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\EntityPersistedEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\EntityRemovedFromPersistenceEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\EntityUpdatedInPersistenceEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyQueryBeforeFetchingObjectCountEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyQueryBeforeFetchingObjectDataEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyResultAfterFetchingObjectCountEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyResultAfterFetchingObjectDataEvent",
    "TYPO3\\CMS\\Extbase\\Event\\Service\\ModifyUploadedFileTargetFilenameEvent",
    "TYPO3\\CMS\\Filelist\\Event\\ProcessFileListActionsEvent",
    "TYPO3\\CMS\\Form\\Event\\AfterCurrentPageIsResolvedEvent",
    "TYPO3\\CMS\\Form\\Event\\AfterFormIsBuiltEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeEmailFinisherInitializedEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeFormIsCreatedEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeFormIsDeletedEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeFormIsDuplicatedEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeFormIsSavedEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeRenderableIsAddedToFormEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeRenderableIsRemovedFromFormEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeRenderableIsRenderedEvent",
    "TYPO3\\CMS\\Form\\Event\\BeforeRenderableIsValidatedEvent",
    "TYPO3\\CMS\\Form\\Mvc\\Persistence\\Event\\AfterFormDefinitionLoadedEvent",
    "TYPO3\\CMS\\FrontendLogin\\Event\\BeforeRedirectEvent",
    "TYPO3\\CMS\\FrontendLogin\\Event\\LoginConfirmedEvent",
    "TYPO3\\CMS\\FrontendLogin\\Event\\LoginErrorOccurredEvent",
    "TYPO3\\CMS\\FrontendLogin\\Event\\LogoutConfirmedEvent",
    "TYPO3\\CMS\\FrontendLogin\\Event\\ModifyLoginFormViewEvent",
    "TYPO3\\CMS\\FrontendLogin\\Event\\ModifyRedirectUrlValidationResultEvent",
    "TYPO3\\CMS\\FrontendLogin\\Event\\PasswordChangeEvent",
    "TYPO3\\CMS\\FrontendLogin\\Event\\SendRecoveryEmailEvent",
    "TYPO3\\CMS\\Frontend\\Authentication\\ModifyResolvedFrontendGroupsEvent",
    "TYPO3\\CMS\\Frontend\\ContentObject\\Event\\ModifyRecordsAfterFetchingContentEvent",
    "TYPO3\\CMS\\Frontend\\Event\\AfterPageAndLanguageIsResolvedEvent",
    "TYPO3\\CMS\\Frontend\\Event\\AfterPageWithRootLineIsResolvedEvent",
    "TYPO3\\CMS\\Frontend\\Event\\BeforePageCacheIdentifierIsHashedEvent",
    "TYPO3\\CMS\\Frontend\\Event\\BeforePageIsResolvedEvent",
    "TYPO3\\CMS\\Frontend\\Event\\FilterMenuItemsEvent",
    "TYPO3\\CMS\\Frontend\\Event\\ModifyHrefLangTagsEvent",
    "TYPO3\\CMS\\Frontend\\Event\\ShouldUseCachedPageDataIfAvailableEvent",
    "TYPO3\\CMS\\Backend\\Backend\\Event\\SystemInformationToolbarCollectorEvent",
    "TYPO3\\CMS\\Backend\\Template\\Components\\ModifyButtonBarEvent",
    "TYPO3\\CMS\\Scheduler\\Event\\AfterTaskExecutionEvent",
    "TYPO3\\CMS\\Scheduler\\Event\\ModifyNewSchedulerTaskWizardItemsEvent",
    "TYPO3\\CMS\\Backend\\History\\Event\\BeforeHistoryRollbackStartEvent",
    "TYPO3\\CMS\\Backend\\History\\Event\\AfterHistoryRollbackFinishedEvent",
    "TYPO3\\CMS\\Redirects\\Event\\AfterAutoCreateRedirectHasBeenPersistedEvent",
    "TYPO3\\CMS\\Redirects\\Event\\BeforeRedirectMatchDomainEvent",
    "TYPO3\\CMS\\Redirects\\Event\\ModifyAutoCreateRedirectRecordBeforePersistingEvent",
    "TYPO3\\CMS\\Redirects\\Event\\ModifyRedirectManagementControllerViewDataEvent",
    "TYPO3\\CMS\\Redirects\\Event\\RedirectWasHitEvent",
    "TYPO3\\CMS\\Redirects\\Event\\SlugRedirectChangeItemCreatedEvent",
    "TYPO3\\CMS\\Redirects\\Event\\AfterPageUrlsForSiteForRedirectIntegrityHaveBeenCollectedEvent",
    "TYPO3\\CMS\\Redirects\\Event\\RedirectIntegrityCheckEvent",
    "TYPO3\\CMS\\Seo\\Event\\ModifyUrlForCanonicalTagEvent",
];

/// A listener that is PHP code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listener {
    pub extension: String,
    pub event: String,
    pub class: String,
    pub method: String,
    /// Identifiers of other listeners, separated by commas, or empty.
    pub before: String,
    pub after: String,
}

impl Listener {
    /// Whether the event decides about access, so that a check may be missing.
    pub fn is_check(&self) -> bool {
        ACCESS_EVENTS.contains(&self.event.as_str())
    }

    /// Whether the listener can be written in Rust now.
    pub fn is_dispatched(&self) -> bool {
        DISPATCHED_EVENTS.contains(&self.event.as_str())
    }
}

impl fmt::Display for Listener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {}: {}::{}",
            self.extension, self.event, self.class, self.method
        )?;
        for (name, listeners) in [("before", &self.before), ("after", &self.after)] {
            if !listeners.is_empty() {
                write!(f, ", {name} {listeners}")?;
            }
        }
        if self.is_check() {
            f.write_str(": this check does not take place")?;
        }
        f.write_str(if self.is_dispatched() {
            " (possible in Rust now)"
        } else {
            " (the Rust code does not dispatch this event yet)"
        })
    }
}

/// Listeners of events that decide about access come first.
pub fn sort(listeners: &mut [Listener]) {
    listeners.sort_by_key(|listener| !listener.is_check());
}
