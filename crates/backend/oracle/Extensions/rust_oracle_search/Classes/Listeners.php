<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleSearch;

use Psr\Http\Message\ResponseInterface;
use TYPO3\CMS\Backend\RecordList\DownloadPreset;
use TYPO3\CMS\Backend\RecordList\Event\BeforeRecordDownloadIsExecutedEvent;
use TYPO3\CMS\Backend\RecordList\Event\BeforeRecordDownloadPresetsAreDisplayedEvent;
use TYPO3\CMS\Backend\Search\Event\BeforeLiveSearchFormIsBuiltEvent;
use TYPO3\CMS\Backend\Search\Event\BeforeSearchInDatabaseRecordProviderEvent;
use TYPO3\CMS\Backend\Search\Event\ModifyConstraintsForLiveSearchEvent;
use TYPO3\CMS\Backend\Search\Event\ModifyQueryForLiveSearchEvent;
use TYPO3\CMS\Backend\Search\Event\ModifyResultItemInLiveSearchEvent;
use TYPO3\CMS\Backend\Search\LiveSearch\ResultItemAction;
use TYPO3\CMS\Backend\Search\LiveSearch\SearchDemand\DemandProperty;
use TYPO3\CMS\Backend\Search\LiveSearch\SearchDemand\DemandPropertyName;
use TYPO3\CMS\Backend\Search\LiveSearch\SearchDemand\SearchDemand;
use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Directive;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Event\InvestigateMutationsEvent;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Event\PolicyMutatedEvent;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Event\PolicyPreparedEvent;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Mutation;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\MutationCollection;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\MutationMode;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\MutationSuggestion;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Policy;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\UriValue;

final class Listeners
{
    #[AsEventListener('rust-oracle-policy')]
    public function changePolicy(PolicyMutatedEvent $event): void
    {
        $scope = (string)$event->scope;
        $host = str_replace([':', '_', '*'], '-', $scope) . ($event->request === null ? '.report' : '') . '.example.org';
        $event->setCurrentPolicy($event->getCurrentPolicy()->mutate(
            new Mutation(MutationMode::Extend, Directive::MediaSrc, new UriValue($host)),
        ));
        if (str_contains((string)$event->request?->getUri()->getQuery(), 'policy=none')) {
            $event->setCurrentPolicy(new Policy());
        }
    }

    #[AsEventListener('rust-oracle-nonce', after: 'typo3/cms-frontend/content-security-policy/avoid-nonce')]
    public function changeNonce(PolicyPreparedEvent $event): void
    {
        $query = $event->request->getUri()->getQuery();
        if (str_contains($query, 'nonce=0')) {
            $event->policyBag->behavior->useNonce = false;
        } elseif (str_contains($query, 'nonce=1') && !$event->response instanceof ResponseInterface) {
            $event->policyBag->behavior->useNonce = true;
        }
    }

    #[AsEventListener('rust-oracle-suggestion')]
    public function suggest(InvestigateMutationsEvent $event): void
    {
        if (!in_array($event->report->details['effective-directive'], ['media-src', 'font-src'], true)) {
            return;
        }
        $suggestion = new MutationSuggestion(
            new MutationCollection(new Mutation(MutationMode::Extend, Directive::MediaSrc, new UriValue('https://suggested.example.org'))),
            'listener',
            5,
            'From a <b>listener</b>',
        );
        $event->setMutationSuggestions($suggestion, ...$event->getMutationSuggestions());
    }

    #[AsEventListener('rust-oracle-presets')]
    public function changePresets(BeforeRecordDownloadPresetsAreDisplayedEvent $event): void
    {
        if ($event->getDatabaseTable() !== 'tt_content') {
            return;
        }
        $event->setPresets([
            ...array_filter($event->getPresets(), static fn(DownloadPreset $preset): bool => $preset->getIdentifier() !== 'removed'),
            new DownloadPreset('Listener ' . $event->getId(), ['uid', 'header'], 'listener'),
        ]);
    }

    #[AsEventListener('rust-oracle-download')]
    public function changeDownload(BeforeRecordDownloadIsExecutedEvent $event): void
    {
        if ($event->getFilename() === 'fail.' . $event->getFormat()) {
            throw new \RuntimeException('No download for you', 1733400003);
        }
        $header = $event->getHeaderRow();
        $header['added'] = 'Added';
        $event->setHeaderRow($header);
        $records = array_filter($event->getRecords(), static fn(array $record): bool => ($record['header'] ?? '') !== '=1+1');
        $event->setRecords(array_map(
            static fn(array $record): array => $record + ['added' => implode(' ', [$event->getTable(), $event->getId(), count($event->getColumnsToRender()), (int)$event->isHideTranslations(), count($event->getModTSconfig())])],
            array_values($records)
        ));
    }

    #[AsEventListener('rust-oracle-search-form')]
    public function changeSearchForm(BeforeLiveSearchFormIsBuiltEvent $event): void
    {
        $event->setHints(['', 'Hint for ' . $event->getSearchDemand()->getQuery()]);
        $event->setAdditionalViewData(['hint' => 'Never seen']);
        if ($event->getSearchDemand()->getPageId() === 60) {
            $event->setSearchDemand($this->demand('From the listener'));
        }
    }

    #[AsEventListener('rust-oracle-search-records')]
    public function changeRecordSearch(BeforeSearchInDatabaseRecordProviderEvent $event): void
    {
        switch ($event->getSearchDemand()->getQuery()) {
            case 'outside':
                $event->setSearchPageIds([66]);
                $event->setSearchDemand($this->demand('needle'));
                break;
            case 'nowhere':
                $event->setSearchPageIds([]);
                $event->setSearchDemand($this->demand('needle'));
                break;
            case 'fewer':
                $event->setSearchPageIds(array_values(array_diff($event->getSearchPageIds(), [60])));
                $event->setSearchDemand($this->demand('needle'));
                break;
            case 'ignored':
                $event->ignoreTable('tt_content');
                $event->setSearchDemand($this->demand('needle'));
                break;
        }
    }

    #[AsEventListener('rust-oracle-search-constraints')]
    public function changeSearchConstraints(ModifyConstraintsForLiveSearchEvent $event): void
    {
        if ($event->getSearchDemand()->getQuery() === 'needle') {
            $uid = ['tt_content' => 1002, 'pages' => 70][$event->getTableName()] ?? 0;
            $event->addConstraint('uid = ' . $uid);
        }
    }

    #[AsEventListener('rust-oracle-search-query')]
    public function changeSearchQuery(ModifyQueryForLiveSearchEvent $event): void
    {
        $uid = ['tt_content' => 315, 'pages' => 69][$event->getTableName()] ?? 0;
        $event->getQueryBuilder()->andWhere('uid <> ' . $uid . ' OR uid IS NULL');
    }

    #[AsEventListener('rust-oracle-search-result')]
    public function changeSearchResult(ModifyResultItemInLiveSearchEvent $event): void
    {
        $item = $event->getResultItem();
        $row = $item->getInternalData()['row'] ?? null;
        $item->setTypeLabel(substr((string)strrchr($item->getProviderClassName(), '\\'), 1) . ' ' . ($row['uid'] ?? '-'));
        $item->addProperty('Default', (string)$item->getDefaultAction()?->getIdentifier());
        $item->addAction((new ResultItemAction('listener'))->setLabel('Listener')->setUrl('/listener'));
        $item->setExtraData($item->getExtraData() + ['listener' => true]);
        if (($row['uid'] ?? 0) === 1002) {
            $item->setItemTitle('Changed')->setLanguage(null)->setThumbnailUrl('/thumbnail.png')->setActions()->setDefaultAction(null);
        }
    }

    private function demand(string $query): SearchDemand
    {
        return new SearchDemand([new DemandProperty(DemandPropertyName::query, $query)]);
    }
}
