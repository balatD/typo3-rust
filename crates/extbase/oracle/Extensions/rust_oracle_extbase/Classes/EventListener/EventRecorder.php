<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleExtbase\EventListener;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\HtmlResponse;
use TYPO3\CMS\Extbase\DomainObject\DomainObjectInterface;
use TYPO3\CMS\Extbase\Event\Configuration\BeforeFlexFormConfigurationOverrideEvent;
use TYPO3\CMS\Extbase\Event\Mvc\AfterRequestDispatchedEvent;
use TYPO3\CMS\Extbase\Event\Mvc\BeforeActionAuthorizationDeniedEvent;
use TYPO3\CMS\Extbase\Event\Mvc\BeforeActionCallEvent;
use TYPO3\CMS\Extbase\Event\Mvc\BeforeActionRateLimitResponseEvent;
use TYPO3\CMS\Extbase\Event\Persistence\AfterObjectThawedEvent;
use TYPO3\CMS\Extbase\Event\Persistence\EntityAddedToPersistenceEvent;
use TYPO3\CMS\Extbase\Event\Persistence\EntityFinalizedAfterPersistenceEvent;
use TYPO3\CMS\Extbase\Event\Persistence\EntityPersistedEvent;
use TYPO3\CMS\Extbase\Event\Persistence\EntityRemovedFromPersistenceEvent;
use TYPO3\CMS\Extbase\Event\Persistence\EntityUpdatedInPersistenceEvent;
use TYPO3\CMS\Extbase\Event\Persistence\ModifyQueryBeforeFetchingObjectCountEvent;
use TYPO3\CMS\Extbase\Event\Persistence\ModifyQueryBeforeFetchingObjectDataEvent;
use TYPO3\CMS\Extbase\Event\Persistence\ModifyResultAfterFetchingObjectCountEvent;
use TYPO3\CMS\Extbase\Event\Persistence\ModifyResultAfterFetchingObjectDataEvent;
use TYPO3\CMS\Extbase\Event\Service\ModifyUploadedFileTargetFilenameEvent;

/**
 * Writes the events of Extbase to a table and replaces what a listener may replace, while
 * EXTCONF/rust_oracle_events is set: "record" or "modify".
 */
final readonly class EventRecorder
{
    public function __construct(private ConnectionPool $connectionPool) {}

    /**
     * @return bool whether to modify the event
     */
    private function record(object $event, string $detail): bool
    {
        $mode = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['rust_oracle_events'] ?? '';
        if ($mode === '') {
            return false;
        }
        $this->connectionPool->getConnectionForTable('tx_rustoracleextbase_event')->insert(
            'tx_rustoracleextbase_event',
            ['name' => substr(strrchr($event::class, '\\'), 1), 'detail' => $detail]
        );
        return $mode === 'modify';
    }

    private function describe(DomainObjectInterface $object): string
    {
        return $object::class . ':' . $object->getUid();
    }

    #[AsEventListener]
    public function flexForm(BeforeFlexFormConfigurationOverrideEvent $event): void
    {
        $detail = json_encode([
            $event->getFrameworkConfiguration()['settings'] ?? null,
            $event->getOriginalFlexFormConfiguration(),
            $event->getFlexFormConfiguration(),
        ]);
        if ($this->record($event, $detail)) {
            $event->setFlexFormConfiguration(['settings' => ['title' => 'From the listener']]);
        }
    }

    #[AsEventListener]
    public function dispatched(AfterRequestDispatchedEvent $event): void
    {
        $this->record($event, $event->getRequest()->getControllerActionName() . ' ' . $event->getResponse()->getStatusCode());
    }

    #[AsEventListener]
    public function denied(BeforeActionAuthorizationDeniedEvent $event): void
    {
        $detail = $event->getControllerClassName() . '::' . $event->getActionMethodName() . ' ' . $event->getFailureReason()->name . ' '
            . json_encode([$event->getAuthorize()->requireLogin, $event->getAuthorize()->requireGroups]);
        if ($this->record($event, $detail)) {
            $event->setResponse(new HtmlResponse('denied by the listener'));
        }
    }

    #[AsEventListener]
    public function action(BeforeActionCallEvent $event): void
    {
        $this->record($event, $event->getControllerClassName() . '::' . $event->getActionMethodName() . ' ' . count($event->getPreparedArguments()));
    }

    #[AsEventListener]
    public function rateLimit(BeforeActionRateLimitResponseEvent $event): void
    {
        $detail = $event->getActionMethodName() . ' ' . $event->getRateLimit()->limit . ' ' . $event->getResponse()->getStatusCode();
        if ($this->record($event, $detail)) {
            $event->setResponse(new HtmlResponse('limited by the listener'));
        }
    }

    #[AsEventListener]
    public function thawed(AfterObjectThawedEvent $event): void
    {
        $this->record($event, $this->describe($event->getObject()) . ' ' . $event->getRecord()['uid']);
    }

    #[AsEventListener]
    public function added(EntityAddedToPersistenceEvent $event): void
    {
        $this->record($event, $this->describe($event->getObject()));
    }

    #[AsEventListener]
    public function finalized(EntityFinalizedAfterPersistenceEvent $event): void
    {
        $this->record($event, $this->describe($event->getObject()));
    }

    #[AsEventListener]
    public function persisted(EntityPersistedEvent $event): void
    {
        $this->record($event, $this->describe($event->getObject()));
    }

    #[AsEventListener]
    public function removed(EntityRemovedFromPersistenceEvent $event): void
    {
        $this->record($event, $this->describe($event->getObject()));
    }

    #[AsEventListener]
    public function updated(EntityUpdatedInPersistenceEvent $event): void
    {
        $this->record($event, $this->describe($event->getObject()));
    }

    #[AsEventListener]
    public function queryCount(ModifyQueryBeforeFetchingObjectCountEvent $event): void
    {
        if ($this->record($event, $event->getQuery()->getType())) {
            $event->setQuery($event->getQuery()->setLimit(2));
        }
    }

    #[AsEventListener]
    public function queryData(ModifyQueryBeforeFetchingObjectDataEvent $event): void
    {
        if ($this->record($event, $event->getQuery()->getType())) {
            $event->setQuery($event->getQuery()->setLimit(2));
        }
    }

    #[AsEventListener]
    public function resultCount(ModifyResultAfterFetchingObjectCountEvent $event): void
    {
        if ($this->record($event, $event->getQuery()->getType() . ' ' . $event->getResult())) {
            $event->setResult($event->getResult() + 10);
        }
    }

    #[AsEventListener]
    public function resultData(ModifyResultAfterFetchingObjectDataEvent $event): void
    {
        if ($this->record($event, $event->getQuery()->getType() . ' ' . count($event->getResult()))) {
            $event->setResult(array_slice($event->getResult(), 0, 1));
        }
    }

    #[AsEventListener]
    public function upload(ModifyUploadedFileTargetFilenameEvent $event): void
    {
        if ($this->record($event, $event->getTargetFilename() . ' ' . $event->getConfiguration()->getPropertyName())) {
            $event->setTargetFilename('listener-' . $event->getTargetFilename());
        }
    }
}
