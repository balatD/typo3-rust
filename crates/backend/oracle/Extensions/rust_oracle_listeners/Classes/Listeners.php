<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleListeners;

use TYPO3\CMS\Backend\Authentication\Event\PasswordHasBeenResetEvent;
use TYPO3\CMS\Backend\Authentication\Event\SwitchUserEvent;
use TYPO3\CMS\Backend\Controller\Event\AfterFileStorageTreeItemsPreparedEvent;
use TYPO3\CMS\Backend\Controller\Event\AfterPageTreeItemsPreparedEvent;
use TYPO3\CMS\Backend\Controller\Event\ModifyAllowedItemsEvent;
use TYPO3\CMS\Backend\ElementBrowser\Event\IsFileSelectableEvent;
use TYPO3\CMS\Backend\Form\Event\ModifyEditFormUserAccessEvent;
use TYPO3\CMS\Backend\Module\BeforeModuleCreationEvent;
use TYPO3\CMS\Backend\Security\SudoMode\Event\SudoModeRequiredEvent;
use TYPO3\CMS\Backend\Security\SudoMode\Event\SudoModeVerifyEvent;
use TYPO3\CMS\Backend\Tree\Repository\BeforePageTreeIsFilteredEvent;
use TYPO3\CMS\Backend\View\Event\ModifyDatabaseQueryForContentEvent;
use TYPO3\CMS\Backend\View\Event\ModifyDatabaseQueryForRecordListingEvent;
use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Core\Authentication\Event\AfterGroupsResolvedEvent;
use TYPO3\CMS\Core\Authentication\Event\AfterUserLoggedInEvent;
use TYPO3\CMS\Core\Authentication\Event\BeforeRequestTokenProcessedEvent;
use TYPO3\CMS\Core\Authentication\Event\BeforeUserLogoutEvent;
use TYPO3\CMS\Core\Authentication\Event\LoginAttemptFailedEvent;
use TYPO3\CMS\Core\Authentication\Event\MfaVerificationFailedEvent;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Domain\Access\RecordAccessGrantedEvent;
use TYPO3\CMS\Core\Domain\Event\BeforePageIsRetrievedEvent;
use TYPO3\CMS\Core\Domain\Event\ModifyDefaultConstraintsForDatabaseQueryEvent;
use TYPO3\CMS\Core\Http\HtmlResponse;
use TYPO3\CMS\Core\Mail\Event\AfterMailerSentMessageEvent;
use TYPO3\CMS\Core\Mail\Event\BeforeMailerSentMessageEvent;
use TYPO3\CMS\Core\PasswordPolicy\Event\EnrichPasswordValidationContextDataEvent;
use TYPO3\CMS\Core\Resource\Event\AfterFileAddedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFileAddedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFileContentsSetEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFileCopiedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFileCreatedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFileDeletedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFileMovedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFileRenamedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFolderAddedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFolderCopiedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFolderDeletedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFolderMovedEvent;
use TYPO3\CMS\Core\Resource\Event\BeforeFolderRenamedEvent;
use TYPO3\CMS\Core\Resource\Event\GeneratePublicUrlForResourceEvent;
use TYPO3\CMS\Core\Resource\Event\ModifyFileDumpEvent;
use TYPO3\CMS\Core\Resource\Exception\InsufficientFileAccessPermissionsException;
use TYPO3\CMS\Core\Security\RequestToken;
use TYPO3\CMS\Core\TypoScript\IncludeTree\Event\BeforeLoadedPageTsConfigEvent;
use TYPO3\CMS\Core\TypoScript\IncludeTree\Event\BeforeLoadedUserTsConfigEvent;
use TYPO3\CMS\Core\TypoScript\IncludeTree\Event\ModifyLoadedPageTsConfigEvent;
use TYPO3\CMS\Frontend\Authentication\ModifyResolvedFrontendGroupsEvent;
use TYPO3\CMS\Frontend\ContentObject\Event\ModifyRecordsAfterFetchingContentEvent;
use TYPO3\CMS\Frontend\Event\AfterPageAndLanguageIsResolvedEvent;
use TYPO3\CMS\Frontend\Event\AfterPageWithRootLineIsResolvedEvent;
use TYPO3\CMS\Frontend\Event\BeforePageCacheIdentifierIsHashedEvent;
use TYPO3\CMS\Frontend\Event\BeforePageIsResolvedEvent;
use TYPO3\CMS\Frontend\Event\FilterMenuItemsEvent;
use TYPO3\CMS\Frontend\Event\ShouldUseCachedPageDataIfAvailableEvent;

/**
 * Each listener acts on records, files and users with certain names only. "Broken" throws.
 */
final readonly class Listeners
{
    public function __construct(private ConnectionPool $connectionPool) {}

    private function log(string $message): void
    {
        $this->connectionPool->getConnectionForTable('sys_log')->insert('sys_log', ['details' => $message]);
    }

    private function fail(): never
    {
        throw new \RuntimeException('The listener failed', 1733400001);
    }

    #[AsEventListener('oracle/record-access')]
    public function recordAccess(RecordAccessGrantedEvent $event): void
    {
        $record = $event->getRecord();
        match ($record['title'] ?? '') {
            'Refused section' => $event->setAccessGranted(false),
            'Granted section' => $event->setAccessGranted(true),
            'Unhidden section' => $event->updateRecord(['fe_group' => ''] + $record),
            'Broken section' => $this->fail(),
            default => null,
        };
    }

    #[AsEventListener('oracle/record-access-later', after: 'oracle/record-access')]
    public function recordAccessLater(RecordAccessGrantedEvent $event): void
    {
        if (($event->getRecord()['title'] ?? '') === 'Refused section') {
            $event->setAccessGranted(true);
        }
    }

    #[AsEventListener('oracle/groups')]
    public function groups(AfterGroupsResolvedEvent $event): void
    {
        $name = $event->getUserData()['username'] ?? '';
        if ($name === 'ungrouped') {
            $event->setGroups([]);
        }
        if ($name === 'grouped') {
            $groups = $event->getGroups();
            $groups[] = ['uid' => 2, 'title' => $event->getSourceDatabaseTable() . ' of ' . implode(',', $event->getOriginalGroupIds())];
            $event->setGroups($groups);
        }
        if ($name === 'broken groups') {
            $this->fail();
        }
    }

    #[AsEventListener('oracle/frontend-groups')]
    public function frontendGroups(ModifyResolvedFrontendGroupsEvent $event): void
    {
        if (($event->getUser()->user['username'] ?? '') === 'demoted') {
            $event->setGroups([]);
        }
        if (isset($event->getRequest()->getCookieParams()['oracle_group'])) {
            $event->setGroups([['uid' => 2, 'title' => 'By cookie']]);
        }
    }

    #[AsEventListener('oracle/form')]
    public function form(ModifyEditFormUserAccessEvent $event): void
    {
        match ($event->getDatabaseRow()['header'] ?? '') {
            'Refused' => $event->denyUserAccess(),
            'Granted' => $event->allowUserAccess(),
            'Broken' => $this->fail(),
            default => null,
        };
    }

    #[AsEventListener('oracle/listing')]
    public function listing(ModifyDatabaseQueryForRecordListingEvent $event): void
    {
        if ($event->getTable() === 'tt_content') {
            $event->getQueryBuilder()->andWhere($event->getQueryBuilder()->expr()->neq('header', $event->getQueryBuilder()->quote('Refused')));
        }
    }

    #[AsEventListener('oracle/content')]
    public function content(ModifyDatabaseQueryForContentEvent $event): void
    {
        $event->getQueryBuilder()->andWhere($event->getQueryBuilder()->expr()->neq('header', $event->getQueryBuilder()->quote('Refused')));
    }

    #[AsEventListener('oracle/constraints')]
    public function constraints(ModifyDefaultConstraintsForDatabaseQueryEvent $event): void
    {
        if ($event->getTable() === 'tt_content') {
            $constraints = $event->getConstraints();
            $constraints['oracle'] = $event->getTableAlias() . ".header <> 'Refused'";
            $event->setConstraints($constraints);
        }
    }

    #[AsEventListener('oracle/retrieved')]
    public function retrieved(BeforePageIsRetrievedEvent $event): void
    {
        if ($event->getPageId() === 110) {
            $event->setPageId(111);
        }
        if ($event->getPageId() === 112) {
            $event->skipGroupAccessCheck();
        }
        if ($event->getPageId() === 113) {
            $this->fail();
        }
    }

    #[AsEventListener('oracle/before-page')]
    public function beforePage(BeforePageIsResolvedEvent $event): void
    {
        if ($event->getPageInformation()->getId() === 114) {
            $event->getPageInformation()->setId(111);
        }
    }

    #[AsEventListener('oracle/after-page')]
    public function afterPage(AfterPageWithRootLineIsResolvedEvent $event): void
    {
        if (($event->getPageInformation()->getPageRecord()['title'] ?? '') === 'Response') {
            $event->setResponse(new HtmlResponse('refused after the root line', 403));
        }
        if (($event->getPageInformation()->getPageRecord()['title'] ?? '') === 'Broken page') {
            $this->fail();
        }
    }

    #[AsEventListener('oracle/after-language')]
    public function afterLanguage(AfterPageAndLanguageIsResolvedEvent $event): void
    {
        if (($event->getPageInformation()->getPageRecord()['title'] ?? '') === 'Later response') {
            $event->setResponse(new HtmlResponse('refused after the language', 403));
        }
    }

    #[AsEventListener('oracle/menu')]
    public function menu(FilterMenuItemsEvent $event): void
    {
        $event->setFilteredMenuItems(array_values(array_filter(
            $event->getFilteredMenuItems(),
            static fn(array $page): bool => ($page['title'] ?? '') !== 'Not in the menu'
        )));
    }

    #[AsEventListener('oracle/records')]
    public function records(ModifyRecordsAfterFetchingContentEvent $event): void
    {
        $event->setRecords(array_values(array_filter(
            $event->getRecords(),
            static fn(array $record): bool => ($record['header'] ?? '') !== 'Filtered'
        )));
    }

    #[AsEventListener('oracle/cache-identifier')]
    public function cacheIdentifier(BeforePageCacheIdentifierIsHashedEvent $event): void
    {
        $event->setPageCacheIdentifierParameters($event->getPageCacheIdentifierParameters() + ['variant' => $event->getRequest()->getHeaderLine('X-Variant')]);
    }

    #[AsEventListener('oracle/cache')]
    public function cache(ShouldUseCachedPageDataIfAvailableEvent $event): void
    {
        if ($event->getRequest()->getHeaderLine('X-Fresh') !== '') {
            $event->setShouldUseCachedPageData(false);
        }
    }

    #[AsEventListener('oracle/dump')]
    public function dump(ModifyFileDumpEvent $event): void
    {
        match ($event->getFile()->getName()) {
            'refused.txt' => $event->setResponse(new HtmlResponse('refused', 403)),
            'broken.txt' => $this->fail(),
            default => null,
        };
    }

    #[AsEventListener('oracle/public-url')]
    public function publicUrl(GeneratePublicUrlForResourceEvent $event): void
    {
        if ($event->getResource()->getName() === 'signed.txt') {
            $event->setPublicUrl('https://cdn.example.com/signed.txt');
        }
    }

    #[AsEventListener('oracle/selectable')]
    public function selectable(IsFileSelectableEvent $event): void
    {
        if ($event->getFile()->getName() === 'refused.txt') {
            $event->denyFileSelection();
        }
    }

    private function protect(string $name): void
    {
        if (str_starts_with($name, 'locked')) {
            throw new InsufficientFileAccessPermissionsException('"' . $name . '" is locked', 1733400002);
        }
    }

    #[AsEventListener('oracle/file-added')]
    public function fileAdded(BeforeFileAddedEvent $event): void
    {
        $this->protect($event->getFileName());
        $event->setFileName(str_replace('renamed', 'by-listener', $event->getFileName()));
    }

    #[AsEventListener('oracle/after-file-added')]
    public function afterFileAdded(AfterFileAddedEvent $event): void
    {
        $this->log('added ' . $event->getFile()->getName() . ' to ' . $event->getFolder()->getIdentifier());
    }

    #[AsEventListener('oracle/file-contents')]
    public function fileContents(BeforeFileContentsSetEvent $event): void
    {
        $this->protect($event->getContent());
    }

    #[AsEventListener('oracle/file-copied')]
    public function fileCopied(BeforeFileCopiedEvent $event): void
    {
        $this->protect($event->getFile()->getName());
    }

    #[AsEventListener('oracle/file-created')]
    public function fileCreated(BeforeFileCreatedEvent $event): void
    {
        $this->protect($event->getFileName());
    }

    #[AsEventListener('oracle/file-deleted')]
    public function fileDeleted(BeforeFileDeletedEvent $event): void
    {
        $this->protect($event->getFile()->getName());
    }

    #[AsEventListener('oracle/file-moved')]
    public function fileMoved(BeforeFileMovedEvent $event): void
    {
        $this->protect($event->getTargetFileName());
    }

    #[AsEventListener('oracle/file-renamed')]
    public function fileRenamed(BeforeFileRenamedEvent $event): void
    {
        $this->protect((string)$event->getTargetFileName());
    }

    #[AsEventListener('oracle/folder-added')]
    public function folderAdded(BeforeFolderAddedEvent $event): void
    {
        $this->protect($event->getFolderName());
    }

    #[AsEventListener('oracle/folder-copied')]
    public function folderCopied(BeforeFolderCopiedEvent $event): void
    {
        $this->protect($event->getFolder()->getName());
    }

    #[AsEventListener('oracle/folder-deleted')]
    public function folderDeleted(BeforeFolderDeletedEvent $event): void
    {
        $this->protect($event->getFolder()->getName());
    }

    #[AsEventListener('oracle/folder-moved')]
    public function folderMoved(BeforeFolderMovedEvent $event): void
    {
        $this->protect($event->getFolder()->getName());
    }

    #[AsEventListener('oracle/folder-renamed')]
    public function folderRenamed(BeforeFolderRenamedEvent $event): void
    {
        $this->protect($event->getTargetName());
    }

    #[AsEventListener('oracle/token')]
    public function token(BeforeRequestTokenProcessedEvent $event): void
    {
        $query = $event->getRequest()->getQueryParams();
        if (isset($query['oracle_token'])) {
            $event->setRequestToken(RequestToken::create('core/user-auth/' . $query['oracle_token']));
        }
        if (isset($query['oracle_no_token'])) {
            $event->setRequestToken(null);
        }
    }

    #[AsEventListener('oracle/logged-in')]
    public function loggedIn(AfterUserLoggedInEvent $event): void
    {
        $name = $event->getUser()->user['username'];
        $this->log('logged in: ' . $event->getUser()->loginType . ' ' . $name);
        if ($name === 'banned') {
            $this->fail();
        }
    }

    #[AsEventListener('oracle/login-failed')]
    public function loginFailed(LoginAttemptFailedEvent $event): void
    {
        $data = $event->getLoginData();
        $this->log('login failed: ' . ($event->isBackendAttempt() ? 'BE' : 'FE') . ' ' . $data['uname'] . ' ' . $data['uident']);
    }

    #[AsEventListener('oracle/mfa-failed')]
    public function mfaFailed(MfaVerificationFailedEvent $event): void
    {
        $name = $event->getUser()->user['username'];
        $properties = $event->getProviderProperties();
        $this->log('second step failed: ' . $name . ' ' . $event->getProviderIdentifier() . ' ' . $properties['attempts'] . ($event->isProviderLocked() ? ' locked' : ''));
        if ($name === 'broken second step') {
            $this->fail();
        }
    }

    #[AsEventListener('oracle/password-reset')]
    public function passwordReset(PasswordHasBeenResetEvent $event): void
    {
        $this->log('password reset: ' . $event->userId);
        if ($event->userId === 24) {
            $this->fail();
        }
    }

    #[AsEventListener('oracle/password-context')]
    public function passwordContext(EnrichPasswordValidationContextDataEvent $event): void
    {
        $data = $event->getContextData();
        $name = $event->getUserData()['username'] ?? '';
        $this->log('password context: ' . json_encode([
            $event->getInitiatingClass(),
            $name,
            array_keys($event->getUserData()),
            $data->getLoginMode(),
            $data->getCurrentPasswordHash() !== '',
            $data->getNewUsername(),
            $data->getNewUserFirstName(),
            $data->getNewUserLastName(),
            $data->getNewUserFullName(),
            $data->getData('currentUsername'),
            $data->getData('currentFullname'),
        ]));
        if ($name === 'reuse') {
            $data->setData('currentPasswordHash', '');
        }
        if ($name === 'broken password') {
            $this->fail();
        }
    }

    #[AsEventListener('oracle/before-mail')]
    public function beforeMail(BeforeMailerSentMessageEvent $event): void
    {
        $message = $event->getMessage();
        $recipient = $message->getTo()[0]->getAddress();
        $this->log('mail to ' . $recipient . ': ' . $message->getSubject());
        $message->getHeaders()->addTextHeader('X-Oracle', 'listener');
        if ($recipient === 'broken@example.com') {
            $this->fail();
        }
    }

    #[AsEventListener('oracle/after-mail')]
    public function afterMail(AfterMailerSentMessageEvent $event): void
    {
        $this->log('mail sent');
    }

    #[AsEventListener('oracle/logout')]
    public function logout(BeforeUserLogoutEvent $event): void
    {
        if (($event->getUser()->user['username'] ?? '') === 'sticky') {
            $event->disableRegularLogoutProcess();
        }
    }

    #[AsEventListener('oracle/switch-user')]
    public function switchUser(SwitchUserEvent $event): void
    {
        $this->log('switched from ' . $event->getCurrentUser()['username'] . ' to ' . $event->getTargetUser()['username']);
        if ($event->getTargetUser()['username'] === 'banned') {
            $this->fail();
        }
    }

    #[AsEventListener('oracle/sudo-required')]
    public function sudoRequired(SudoModeRequiredEvent $event): void
    {
        $body = $event->getClaim()->instruction->getParsedBody();
        if (($body['oracle'] ?? '') === 'trusted') {
            $event->setVerificationRequired(false);
        }
    }

    #[AsEventListener('oracle/sudo-verify')]
    public function sudoVerify(SudoModeVerifyEvent $event): void
    {
        $this->log('verify ' . count($event->getClaim()->subjects) . ($event->isUseInstallToolPassword() ? ' install' : ''));
        if ($event->getPassword() === 'second factor') {
            $event->setVerified(true);
        }
    }

    #[AsEventListener('oracle/page-tree')]
    public function pageTree(AfterPageTreeItemsPreparedEvent $event): void
    {
        $event->setItems(array_values(array_filter(
            $event->getItems(),
            static fn(array $item): bool => $item['_page']['title'] !== 'Refused section'
        )));
    }

    #[AsEventListener('oracle/page-tree-filter')]
    public function pageTreeFilter(BeforePageTreeIsFilteredEvent $event): void
    {
        if ($event->searchPhrase === 'special') {
            $event->searchUids[] = 2;
            $event->searchParts = $event->searchParts->with("title = 'Storage'");
        }
        if ($event->searchPhrase === 'Home') {
            $event->queryBuilder->andWhere("title <> 'Content from Home'");
        }
    }

    #[AsEventListener('oracle/file-tree')]
    public function fileTree(AfterFileStorageTreeItemsPreparedEvent $event): void
    {
        $event->setItems(array_values(array_filter(
            $event->getItems(),
            static fn(array $item): bool => $item['resource']->getName() !== 'secret'
        )));
    }

    #[AsEventListener('oracle/link-browser')]
    public function linkBrowser(ModifyAllowedItemsEvent $event): void
    {
        $event->removeAllowedItem('telephone');
    }

    #[AsEventListener('oracle/module')]
    public function module(BeforeModuleCreationEvent $event): void
    {
        if ($event->getIdentifier() === 'listeners_module') {
            $event->setConfigurationValue('access', 'admin');
            $event->setConfigurationValue('path', '/module/changed');
        }
    }

    #[AsEventListener('oracle/user-tsconfig')]
    public function userTsConfig(BeforeLoadedUserTsConfigEvent $event): void
    {
        $event->addTsConfig('options.hideModules = web_info');
    }

    #[AsEventListener('oracle/page-tsconfig')]
    public function pageTsConfig(BeforeLoadedPageTsConfigEvent $event): void
    {
        $event->addTsConfig("mod.web_list.table.sys_category.hideTable = 1\nmod.web_list.table.backend_layout.hideTable = 1");
    }

    #[AsEventListener('oracle/page-tsconfig-loaded')]
    public function pageTsConfigLoaded(ModifyLoadedPageTsConfigEvent $event): void
    {
        $page = $event->getRootLine();
        if ((end($page)['title'] ?? '') === 'Storage') {
            $event->setTsConfig([...$event->getTsConfig(), 'oracle' => 'mod.web_list.table.backend_layout.hideTable = 0']);
        }
    }
}
