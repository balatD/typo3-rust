<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Page;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\DateTimeAspect;
use TYPO3\CMS\Core\Context\LanguageAspect;
use TYPO3\CMS\Core\Context\UserAspect;
use TYPO3\CMS\Core\Context\VisibilityAspect;
use TYPO3\CMS\Core\Context\WorkspaceAspect;
use TYPO3\CMS\Core\Database\Connection;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Database\Query\Restriction\DefaultRestrictionContainer;
use TYPO3\CMS\Core\Database\Query\Restriction\DeletedRestriction;
use TYPO3\CMS\Core\Database\Query\Restriction\DocumentTypeExclusionRestriction;
use TYPO3\CMS\Core\Database\Query\Restriction\EndTimeRestriction;
use TYPO3\CMS\Core\Database\Query\Restriction\FrontendGroupRestriction;
use TYPO3\CMS\Core\Database\Query\Restriction\FrontendRestrictionContainer;
use TYPO3\CMS\Core\Database\Query\Restriction\HiddenRestriction;
use TYPO3\CMS\Core\Database\Query\Restriction\PageIdListRestriction;
use TYPO3\CMS\Core\Database\Query\Restriction\QueryRestrictionContainerInterface;
use TYPO3\CMS\Core\Database\Query\Restriction\RootLevelRestriction;
use TYPO3\CMS\Core\Database\Query\Restriction\StartTimeRestriction;
use TYPO3\CMS\Core\Database\Query\Restriction\WorkspaceRestriction;
use TYPO3\CMS\Core\Domain\DateTimeFactory;
use TYPO3\CMS\Core\Domain\Page;
use TYPO3\CMS\Core\Domain\Repository\PageRepository;
use TYPO3\CMS\Core\Schema\TcaSchemaFactory;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Core\Utility\RootlineUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records PageRepository and RootlineUtility results for the Rust port.
 *
 * Every call runs on a fresh runtime and rootline cache, with its own context and globals.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/page/oracle/PageOracleTest.php
 */
final class PageOracleTest extends FunctionalTestCase
{
    private const TABLES = ['pages', 'tt_content', 'sys_category', 'sys_file_metadata', 'sys_refindex'];
    private const TCA_TABLES = ['pages', 'tt_content', 'sys_category', 'sys_file_metadata', 'be_users'];
    private const TIME = 1700000000;
    private const UPSTREAM = 'typo3/sysext/core/Tests/Functional/';
    private const FRONTEND = 'typo3/sysext/frontend/Tests/Functional/';
    private const OWN = 'crates/page/oracle/Fixtures/';
    private const SPECIAL_PAGE_PROPERTIES = [
        '_language',
        '_LOCALIZED_UID',
        '_REQUESTED_OVERLAY_LANGUAGE',
        '_MP_PARAM',
        '_ORIG_uid',
        '_ORIG_pid',
        '_SHORTCUT_ORIGINAL_PAGE_UID',
        '_MOUNT_POINT_ORIGINAL_PAGE_PID',
        '_TRANSLATION_SOURCE',
    ];
    private const RESTRICTIONS = [
        'Deleted' => DeletedRestriction::class,
        'Hidden' => HiddenRestriction::class,
        'StartTime' => StartTimeRestriction::class,
        'EndTime' => EndTimeRestriction::class,
        'FrontendGroup' => FrontendGroupRestriction::class,
        'Workspace' => WorkspaceRestriction::class,
        'RootLevel' => RootLevelRestriction::class,
        'PageIdList' => PageIdListRestriction::class,
        'DocumentTypeExclusion' => DocumentTypeExclusionRestriction::class,
    ];

    protected array $coreExtensionsToLoad = ['workspaces'];
    protected array $testExtensionsToLoad = [
        'typo3/sysext/core/Tests/Functional/Fixtures/Extensions/test_rootlineutility',
    ];

    private static array $environment = [];
    private static array $scenarios = [];

    public static function scenarios(): \Generator
    {
        $corePages = self::UPSTREAM . 'Fixtures/pages.csv';
        yield 'core pages' => [[$corePages], [], self::corePagesCalls()];
        yield 'check if page is hidden' => [[$corePages, self::UPSTREAM . 'Domain/Repository/Fixtures/checkIfPageIsHidden.csv'], [], self::checkIfPageIsHiddenCalls()];
        yield 'page overlay in workspace' => [[$corePages, self::UPSTREAM . 'Domain/Repository/Fixtures/getPageOverlayInWorkspace.csv'], [], self::pageOverlayInWorkspaceCalls()];
        yield 'group restricted mount point target' => [[$corePages], [['pages', ['fe_group' => '1'], ['uid' => 1001]]], self::groupRestrictedMountPointCalls()];
        foreach ([['-2', ''], ['', '-2'], ['1', '2,3']] as [$defaultGroups, $translationGroups]) {
            yield 'overlay keeps groups ' . $defaultGroups . ' / ' . $translationGroups => [
                [$corePages],
                [['pages', ['fe_group' => $defaultGroups], ['uid' => 1]], ['pages', ['fe_group' => $translationGroups], ['uid' => 901]]],
                [['getPageOverlay', [['@call' => ['getPage', [1, true], self::context()]], 1], self::context()]],
            ];
        }
        yield 'rootline utility' => [[self::UPSTREAM . 'Utility/Fixtures/RootlineUtilityImport.csv'], [], self::rootlineCalls()];
        foreach ([1, 2] as $variant) {
            yield 'mount point variant ' . $variant => [[self::UPSTREAM . 'Utility/Fixtures/RootlineUtility_MountPointVariant' . $variant . '.csv'], [], self::mountPointVariantCalls()];
        }
        yield 'menu processor mount points' => [[self::FRONTEND . 'DataProcessing/DataSet/MenuProcessorMountPoints.csv'], [], self::menuMountPointCalls()];
        yield 'localized link pages' => [[self::FRONTEND . 'Fixtures/pages_doktype_link_localized.csv'], [], self::localizedLinkCalls()];
        yield 'self referencing link page' => [[self::FRONTEND . 'Fixtures/pages-doktype-link-self-reference.csv'], [], [
            ['getMenu', [1], self::context()],
            ['resolveLinkPage', [['@row' => ['pages', 8]], false], self::context()],
            ['resolveReferencedPageRecord', [['@row' => ['pages', 8]], [], 20, false], self::context()],
        ]];
        yield 'shortcuts and links' => [[self::OWN . 'repository.csv'], [], self::shortcutCalls()];
        yield 'languages' => [[self::OWN . 'repository.csv'], [], self::languageCalls()];
        yield 'visibility and mount points' => [[self::OWN . 'repository.csv'], [], self::visibilityCalls()];
        yield 'workspaces' => [[self::OWN . 'repository.csv'], [], self::workspaceCalls()];
        yield 'deep and broken rootlines' => [[self::OWN . 'deepTree.csv'], [], self::deepTreeCalls()];
        $relations = [
            'local relations only' => ['categories', 'categories_other'],
            'foreign relations only' => ['media', 'tx_testrootlineutility_hotels'],
            'no relations' => ['categories', 'categories_other', 'media', 'tx_testrootlineutility_hotels'],
        ];
        foreach ($relations as $name => $removedColumns) {
            yield 'rootline with ' . $name => [[self::UPSTREAM . 'Utility/Fixtures/RootlineUtilityImport.csv'], [], self::relationCalls(), $removedColumns];
        }
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $csvFiles, array $updates, array $calls, array $removedPagesColumns = []): void
    {
        self::$environment = $this->environment();
        $scenario = [];
        if ($removedPagesColumns !== []) {
            foreach ($removedPagesColumns as $column) {
                unset($GLOBALS['TCA']['pages']['columns'][$column]);
            }
            $this->get(TcaSchemaFactory::class)->rebuild($GLOBALS['TCA']);
            $scenario['tca'] = $this->environment()['tca'];
        }
        foreach ($csvFiles as $csvFile) {
            $this->importCSVDataSet(ORIGINAL_ROOT . $csvFile);
        }
        foreach ($updates as [$table, $values, $identifiers]) {
            $this->get(ConnectionPool::class)->getConnectionForTable($table)->update($table, $values, $identifiers);
        }
        $database = [];
        foreach (self::TABLES as $table) {
            $database[$table] = $this->allRows($table);
        }
        $recorded = [];
        foreach ($calls as [$method, $args, $context]) {
            $recorded[] = $this->invoke($method, $args, $context);
        }
        self::$scenarios[$this->dataName()] = $scenario + ['database' => $database, 'calls' => $recorded];
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR;
        $scenarios = [];
        foreach (self::$scenarios as $name => $scenario) {
            $calls = array_map(static fn(array $call): string => json_encode($call, $flags), $scenario['calls']);
            unset($scenario['calls']);
            $scenarios[] = json_encode((string)$name, $flags) . ': ' . substr(json_encode($scenario, $flags), 0, -1)
                . ', "calls": [' . "\n" . implode(",\n", $calls) . "\n]}";
        }
        $json = '{"environment": ' . json_encode(self::$environment, $flags) . ",\n" . '"scenarios": {' . "\n"
            . implode(",\n", $scenarios) . "\n}}\n";
        file_put_contents(__DIR__ . '/../tests/fixtures/page-oracle.json', $json);
    }

    private static function corePagesCalls(): array
    {
        $live = self::context();
        $l1 = self::context(['language' => self::language(1)]);
        $l1Mixed = self::context(['language' => self::language(1, LanguageAspect::OVERLAYS_MIXED, [0])]);
        $l1Free = self::context(['language' => self::language(1, LanguageAspect::OVERLAYS_OFF, [0])]);
        $l1Fallback = self::context(['language' => self::language(1, LanguageAspect::OVERLAYS_ON_WITH_FLOATING, [0])]);
        $workspace = self::context(['workspace' => 987654321]);
        $group = self::context(['groupIds' => [0, -2]]);
        $hidden = self::context(['visibility' => self::visibility(true)]);
        $calls = [];
        foreach ([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 901, 903, 1000, 1001, 1002, 1003, 1004, 99999] as $uid) {
            foreach ([$live, $l1, $l1Mixed, $l1Free, $workspace, $group] as $context) {
                $calls[] = ['getPage', [$uid, false], $context];
            }
            foreach ([$live, $l1] as $context) {
                $calls[] = ['getPage', [$uid, true], $context];
            }
            foreach ([$live, $l1, $workspace] as $context) {
                $calls[] = ['getPage_noCheck', [$uid], $context];
                $calls[] = ['rootline', [$uid, ''], $context];
            }
            $calls[] = ['getMountPointInfo', [$uid], $live];
        }
        foreach ([0, 1, 2, 3, 1000, [2, 3], [1, 1000]] as $pid) {
            foreach ([$live, $l1, $l1Mixed, $workspace, $group, $hidden] as $context) {
                $calls[] = ['getMenu', [$pid], $context];
            }
        }
        $calls[] = ['getMenu', [1, 'uid,title,doktype', 'title DESC'], $live];
        $calls[] = ['getMenu', [[1, 2], '*', 'sorting DESC, uid', 'AND pages.doktype = 0', false, true], $group];
        $calls[] = ['getMenu', [1000, 'uid, pid, doktype, mount_pid, mount_pid_ol', ''], $l1];
        foreach ([$live, $l1, $group] as $context) {
            $calls[] = ['getMenuForPages', [[1, 5, 6, 901, 1003]], $context];
        }
        $calls[] = ['getMenuForPages', [[1, 5, 6], '*', 'sorting', '', true, true], $live];
        foreach ([[1, 1], [4, 1], [1, 2], [901, 1], [1003, 1]] as [$uid, $language]) {
            $calls[] = ['getPageOverlay', [$uid, $language], $live];
        }
        foreach ([1, 4, 6] as $uid) {
            $calls[] = ['getPageOverlay', [['@row' => ['pages', $uid]], 1], $live];
        }
        $calls[] = ['getPageOverlay', [['@row' => ['pages', 1]], null], $l1];
        $calls[] = ['getPageOverlay', [['@row' => ['pages', 1]], ['@language' => self::language(1, LanguageAspect::OVERLAYS_MIXED, [0])]], $live];
        $calls[] = ['getPageOverlay', [['@call' => ['getPage', [1, false], $l1]], 1], $l1];
        $calls[] = ['getPagesOverlay', [[1], null], $l1];
        $calls[] = ['getPagesOverlay', [[1, 5, 15], null], $l1];
        $calls[] = ['getPagesOverlay', [[1, 4, 5, 8], null], $l1];
        $calls[] = ['getPagesOverlay', [[1, 4, 5, 8], null], $live];
        $calls[] = ['getPagesOverlay', [[], null], $l1];
        $calls[] = ['getPagesOverlay', [[['@row' => ['pages', 1]], ['@row' => ['pages', 7]], ['@row' => ['pages', 9]]], null], $l1];
        $calls[] = ['getPagesOverlay', [[1 => ['@row' => ['pages', 1]], 5 => ['@row' => ['pages', 5]]], null], $l1];
        $calls[] = ['getPagesOverlay', [[['@call' => ['getPage', [6, true], $live]]], null], $l1];
        $calls[] = ['getPagesOverlay', [[['@row' => ['pages', 1]], 5], 1], $live];
        foreach ([[[], 1], [[0], 1], [['1'], 0], [[1], 1], [[1], 2], [[1000], 99], [[3, 1], 1]] as $args) {
            $calls[] = ['getPageIdsRecursive', $args, $live];
        }
        foreach ([[-1, 1], [0, 1], [1, 1], [1, 2], [1, 2, 1], [1, 2, 0, [3]], [1, 2, 0, [], true], [1000, 99], [1003, 5], [99999, 1], [1, 0]] as $args) {
            $calls[] = ['getDescendantPageIdsRecursive', array_replace([0, 0, 0, [], false], $args), $live];
        }
        $calls[] = ['getDescendantPageIdsRecursive', [1, 2, 0, [], false], $group];
        foreach ([1, 2, 3, 4, 5, 99] as $uid) {
            $calls[] = ['getRawRecord', ['tt_content', $uid, ['*']], $live];
        }
        $calls[] = ['getRawRecord', ['pages', 1, ['uid', 'title']], $live];
        $calls[] = ['getRawRecord', ['pages', 0, ['*']], $live];
        $calls[] = ['getRawRecord', ['tx_unknown', 1, ['*']], $live];
        $calls[] = ['getRawRecord', ['pages', 11, ['*']], $workspace];
        foreach ([1, 2, 3, 5] as $uid) {
            foreach ([$l1Fallback, $l1Mixed, $live, $l1Free] as $context) {
                $calls[] = ['getLanguageOverlay', ['tt_content', ['@row' => ['tt_content', $uid]], null], $context];
            }
        }
        $calls[] = ['getLanguageOverlay', ['pages', ['@row' => ['pages', 1]], null], $l1];
        $calls[] = ['getLanguageOverlay', ['pages', ['@row' => ['pages', 4]], null], $l1];
        $calls[] = ['getLanguageOverlay', ['pages', ['@row' => ['pages', 1]], ['@language' => self::language(1)]], $live];
        foreach ([1, 2, 3, 5, 99] as $uid) {
            foreach ([false, true] as $checkPage) {
                $calls[] = ['checkRecord', ['tt_content', $uid, $checkPage], $live];
            }
        }
        foreach ([1, 6, 11] as $uid) {
            foreach ([$live, $group, $workspace] as $context) {
                $calls[] = ['checkRecord', ['pages', $uid, false], $context];
            }
        }
        $calls[] = ['checkRecord', ['tx_unknown', 1, false], $live];
        $scheduledContent = self::context(['visibility' => self::visibility(false, true, true)]);
        foreach (['pages', 'tt_content', 'sys_category', 'sys_file_metadata', 'be_users', 'tx_unknown'] as $table) {
            foreach ([$live, self::context(['workspace' => 2]), $hidden, $group, $scheduledContent] as $context) {
                $calls[] = ['getDefaultConstraints', [$table, [], null], $context];
            }
        }
        $calls[] = ['getDefaultConstraints', ['tt_content', ['fe_group'], null], $live];
        $calls[] = ['getDefaultConstraints', ['tt_content', ['disabled' => true, 'starttime' => false], 'c'], $live];
        $calls[] = ['getDefaultConstraints', ['pages', ['pid' => true, 'endtime' => true], null], $workspace];
        $calls[] = ['getDefaultConstraints', ['pages', [], 'p'], self::context(['date' => 1700000059])];
        foreach ([$live, $group, self::context(['groupIds' => [1, 2, 3]])] as $context) {
            $calls[] = ['getMultipleGroupsWhereClause', ['pages.fe_group', 'pages'], $context];
        }
        $calls[] = ['getMultipleGroupsWhereClause', ['c.fe_group', 'tt_content'], $group];
        $ids = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 901, 1000, 1001, 1002, 1003, 1004];
        foreach ([$live, $workspace, $group, $hidden] as $context) {
            $calls[] = ['filterAccessiblePageIds', [$ids, null], $context];
        }
        $calls[] = ['filterAccessiblePageIds', [[], null], $live];
        $calls[] = ['versionOL', ['pages', ['@row' => ['pages', 11]], false, false], $workspace];
        $calls[] = ['getWorkspaceVersionOfRecord', ['pages', ['@row' => ['pages', 11]], false], $workspace];
        foreach ([[], ['uid' => 0], ['uid' => 1], ['t3ver_oid' => 1]] as $row) {
            $calls[] = ['versionOL', ['pages', $row, false, false], self::context(['workspace' => 4])];
        }
        return $calls;
    }

    private static function checkIfPageIsHiddenCalls(): array
    {
        $live = self::context();
        $workspace = self::context(['workspace' => 1]);
        $workspaceHidden = self::context(['workspace' => 1, 'visibility' => self::visibility(true)]);
        $calls = [];
        foreach ([2000, 2001, 2002, 2003, 2004, 2005, 2006, 2007, 2008, 2102, 2103, 2999] as $uid) {
            foreach ([$workspace, $live] as $context) {
                $calls[] = ['checkIfPageIsHidden', [$uid, ['@language' => self::language(0)]], $context];
                $calls[] = ['getPage', [$uid, false], $context];
                $calls[] = ['rootline', [$uid, ''], $context];
            }
            $calls[] = ['checkIfPageIsHidden', [$uid, ['@language' => self::language(1, LanguageAspect::OVERLAYS_ON_WITH_FLOATING, [0])]], $workspace];
            $calls[] = ['getPage', [$uid, false], $workspaceHidden];
            $calls[] = ['getPage_noCheck', [$uid], $workspace];
            if ($uid === 2999) {
                continue;
            }
            foreach ([[false, false], [true, false], [false, true]] as [$unsetMovePointers, $bypassEnableFieldsCheck]) {
                $calls[] = ['versionOL', ['pages', ['@row' => ['pages', $uid]], $unsetMovePointers, $bypassEnableFieldsCheck], $workspace];
            }
            foreach ([[$workspace, false], [$workspace, true], [$workspaceHidden, false]] as [$context, $bypassEnableFieldsCheck]) {
                $calls[] = ['getWorkspaceVersionOfRecord', ['pages', ['@row' => ['pages', $uid]], $bypassEnableFieldsCheck], $context];
            }
        }
        $calls[] = ['checkIfPageIsHidden', [0, ['@language' => self::language(0)]], $workspace];
        foreach ([$workspace, $live, $workspaceHidden] as $context) {
            $calls[] = ['getMenu', [1], $context];
            $calls[] = ['getDescendantPageIdsRecursive', [1, 1, 0, [], false], $context];
            $calls[] = ['filterAccessiblePageIds', [[2000, 2001, 2002, 2003, 2004, 2005, 2006, 2007, 2008, 2102], null], $context];
        }
        return $calls;
    }

    private static function pageOverlayInWorkspaceCalls(): array
    {
        $live = self::context();
        $workspace = self::context(['workspace' => 1]);
        $l1 = self::context(['language' => self::language(1)]);
        $workspaceL1 = self::context(['workspace' => 1, 'language' => self::language(1)]);
        $workspaceL1Mixed = self::context(['workspace' => 1, 'language' => self::language(1, LanguageAspect::OVERLAYS_MIXED, [0])]);
        $calls = [];
        foreach ([3000, 3001, 3002, 3003, 3004, 3005, 3006] as $uid) {
            foreach ([$workspace, $live] as $context) {
                $calls[] = ['getPageOverlay', [$uid, 1], $context];
            }
            foreach ([$workspaceL1, $l1] as $context) {
                $calls[] = ['getPage', [$uid, false], $context];
                $calls[] = ['rootline', [$uid, ''], $context];
            }
        }
        foreach ([3010, 3011, 3012, 3013, 3014, 3020, 3021, 3022, 3024, 3025, 3026] as $uid) {
            $calls[] = ['versionOL', ['pages', ['@row' => ['pages', $uid]], false, false], $workspace];
        }
        foreach ([$workspaceL1, $l1, $workspaceL1Mixed] as $context) {
            $calls[] = ['getMenu', [1], $context];
        }
        $calls[] = ['getPagesOverlay', [[3000, 3001, 3002, 3003, 3004, 3005, 3006], 1], $workspace];
        return $calls;
    }

    private static function groupRestrictedMountPointCalls(): array
    {
        $visitor = self::context(['groupIds' => [0, -2]]);
        return [
            ['getMenu', [[1000], '*', 'sorting', '', true, true], $visitor],
            ['getMenu', [[1000]], $visitor],
            ['getMenu', [[1000]], self::context(['groupIds' => [1]])],
            ['getPage', [1001, false], $visitor],
            ['getPage', [1001, true], $visitor],
            ['rootline', [1001, ''], $visitor],
        ];
    }

    private static function rootlineCalls(): array
    {
        $live = self::context();
        $l1 = self::context(['language' => self::language(1)]);
        $workspace1 = self::context(['workspace' => 1]);
        $workspace2 = self::context(['workspace' => 2]);
        $workspace2L1 = self::context(['workspace' => 2, 'language' => self::language(1)]);
        $uids = [
            1, 1000, 1001, 1002, 1003, 1004, 1010, 1011, 1020, 1021, 1022,
            2000, 2001, 2002, 2010, 2011, 2020, 2021, 2022, 2030, 2031, 2032, 2040, 2041, 2042, 2043,
            3000, 3001, 3010, 3020, 3021, 3030, 3040, 3041, 3050, 3051,
            4000, 4010, 4020, 4021, 4030, 4040, 4041, 4050, 4051, 4060, 4061, 4062,
            5000, 5010, 6000, 6010, 7000, 7010, 7020, 8000, 8010, 8020, 8100, 2, 9000, 9010, 9020, 99999,
        ];
        $calls = [];
        foreach ($uids as $uid) {
            foreach ([$live, $l1, $workspace2, $workspace2L1] as $context) {
                $calls[] = ['rootline', [$uid, ''], $context];
            }
        }
        foreach ([1000, 1001, 1002, 1003, 1004, 1010, 1011, 1020, 1021, 1022, 8000, 8010, 8020, 8100] as $uid) {
            $calls[] = ['rootline', [$uid, ''], $workspace1];
        }
        foreach ([5000, 5010] as $uid) {
            foreach ([true, false] as $includeHiddenContent) {
                $calls[] = ['rootline', [$uid, ''], self::context(['visibility' => self::visibility(false, $includeHiddenContent)])];
            }
        }
        foreach ([6000, 6010] as $uid) {
            foreach ([[1713132000, true], [1713132000, false], [1713000000, false], [1714000000, false], [1000000000, false], [2000000000, true]] as [$date, $scheduled]) {
                $calls[] = ['rootline', [$uid, ''], self::context(['date' => $date, 'visibility' => self::visibility(false, false, $scheduled)])];
            }
        }
        $mountPoints = [
            [1001, '1001-9010'], [1010, '1010-9020'], [1001, '1001-9020'], [1, '1-99'], [1001, ' 1001-9010 , abc'],
            [1000, '1001-9010'], [1003, '1001-9010'], [1003, '1000-9000'], [1001, '1001-9010,1000-9000'], [1001, 'x-1'],
            [9010, '9010-1001'], [1003, '1000-9000,1001-9010'],
        ];
        foreach ($mountPoints as [$uid, $mountPointParameter]) {
            foreach ([$live, $l1, $workspace2] as $context) {
                $calls[] = ['rootline', [$uid, $mountPointParameter], $context];
            }
        }
        $calls[] = ['rootline', [1001, '1001-9010'], self::context(['enableMountPids' => false])];
        $calls[] = ['rootline', [1001, ''], self::context(['enableMountPids' => false])];
        foreach ([1, 1000, 1010, 1020, 1021, 2030, 3000, 4000] as $pid) {
            foreach ([$live, $workspace1, $workspace2, $workspace2L1] as $context) {
                $calls[] = ['getMenu', [$pid], $context];
            }
        }
        foreach ([$live, $workspace1, $workspace2] as $context) {
            $calls[] = ['getDescendantPageIdsRecursive', [1, 99, 0, [], false], $context];
            $calls[] = ['getDescendantPageIdsRecursive', [2, 99, 0, [], false], $context];
        }
        foreach ([9000, 9010, 9020] as $uid) {
            $calls[] = ['getMountPointInfo', [$uid], $live];
        }
        foreach ([1000, 1001, 1002, 1003, 1004, 1011, 1020, 1022, 2032, 2043, 3051, 4062] as $uid) {
            foreach ([$live, $workspace1, $workspace2, $workspace2L1] as $context) {
                $calls[] = ['getPage', [$uid, false], $context];
            }
            $calls[] = ['versionOL', ['pages', ['@row' => ['pages', $uid]], true, false], $workspace2];
            $calls[] = ['getWorkspaceVersionOfRecord', ['pages', ['@row' => ['pages', $uid]], false], $workspace2];
        }
        return $calls;
    }

    private static function mountPointVariantCalls(): array
    {
        $live = self::context();
        return [
            ['rootline', [10002, '10000-10100'], $live],
            ['rootline', [10001, '10000-10100'], $live],
            ['rootline', [10000, '10000-10100'], $live],
            ['rootline', [10100, ''], $live],
            ['rootline', [10002, ''], $live],
            ['getMountPointInfo', [10100], $live],
            ['getMenu', [0], $live],
            ['getMenu', [10100], $live],
            ['getDescendantPageIdsRecursive', [10100, 5, 0, [], false], $live],
            ['getPageIdsRecursive', [[10100], 5], $live],
        ];
    }

    private static function menuMountPointCalls(): array
    {
        $live = self::context();
        $calls = [];
        foreach ([1, 4, 6, 8, 10, 12] as $pid) {
            $calls[] = ['getMenu', [$pid], $live];
        }
        $calls[] = ['getMenu', [1, '*', 'sorting', '', false], $live];
        foreach ([[7, '7-5'], [3, ''], [7, '7-13'], [5, ''], [7, '7-5,6-13']] as [$uid, $mountPointParameter]) {
            $calls[] = ['rootline', [$uid, $mountPointParameter], $live];
        }
        foreach ([5, 13, 7] as $uid) {
            $calls[] = ['getMountPointInfo', [$uid], $live];
            $calls[] = ['getPage', [$uid, false], $live];
        }
        foreach ([1, 4, 5, 12] as $uid) {
            $calls[] = ['getDescendantPageIdsRecursive', [$uid, 5, 0, [], false], $live];
        }
        $calls[] = ['resolveShortcutPage', [['@row' => ['pages', 9]], false], $live];
        $calls[] = ['resolveLinkPage', [['@row' => ['pages', 11]], false], $live];
        return $calls;
    }

    private static function localizedLinkCalls(): array
    {
        $live = self::context();
        $l1 = self::context(['language' => self::language(1)]);
        $l1Mixed = self::context(['language' => self::language(1, LanguageAspect::OVERLAYS_MIXED, [0])]);
        $calls = [];
        foreach ([$live, $l1, $l1Mixed] as $context) {
            $calls[] = ['getMenu', [1000], $context];
            $calls[] = ['getPage', [1002, false], $context];
        }
        $calls[] = ['resolveLinkPage', [['@row' => ['pages', 1002]], false], $live];
        $calls[] = ['resolveLinkPage', [['@row' => ['pages', 1003]], false], $live];
        $calls[] = ['resolveLinkPage', [['@call' => ['getPage', [1002, false], $l1]], false], $l1];
        return $calls;
    }

    private static function shortcutCalls(): array
    {
        $live = self::context();
        $calls = [];
        foreach (range(100, 160) as $uid) {
            $calls[] = ['resolveShortcutPage', [['@row' => ['pages', $uid]], false], $live];
            $calls[] = ['resolveLinkPage', [['@row' => ['pages', $uid]], false], $live];
        }
        $calls[] = ['resolveShortcutPage', [['@row' => ['pages', 157]], false], self::context(['groupIds' => [5]])];
        $calls[] = ['resolveShortcutPage', [['@row' => ['pages', 157]], true], $live];
        $calls[] = ['resolveShortcutPage', [['@row' => ['pages', 104]], false], self::context(['visibility' => self::visibility(true)])];
        $calls[] = ['resolveShortcutPage', [['@call' => ['getPage', [108, false], $live]], false], $live];
        $calls[] = ['resolveReferencedPageRecord', [['@row' => ['pages', 108]], [], 20, false], $live];
        $calls[] = ['resolveReferencedPageRecord', [['@row' => ['pages', 103]], [], 0, false], $live];
        $calls[] = ['resolveReferencedPageRecord', [['@row' => ['pages', 103]], [103], 20, false], $live];
        $calls[] = ['resolveReferencedPageRecord', [['@row' => ['pages', 101]], [], 20, false], $live];
        $calls[] = ['resolveReferencedPageRecord', [['@row' => ['pages', 156]], [], 1, false], $live];
        foreach ([$live, self::context(['groupIds' => [5]]), self::context(['visibility' => self::visibility(true)])] as $context) {
            $calls[] = ['getMenu', [100], $context];
        }
        $calls[] = ['getMenu', [105], $live];
        $calls[] = ['getMenu', [159], $live];
        $calls[] = ['getMenu', [100, '*', 'sorting', '', false], $live];
        $calls[] = ['getMenu', [100, '*', 'sorting', 'AND pages.title LIKE \'Link%\''], $live];
        $calls[] = ['getMenuForPages', [[103, 104, 111, 113, 115, 116, 118]], $live];
        return $calls;
    }

    private static function languageCalls(): array
    {
        $contexts = [
            self::context(['language' => self::language(1)]),
            self::context(['language' => self::language(1, LanguageAspect::OVERLAYS_MIXED, [0])]),
            self::context(['language' => self::language(1, LanguageAspect::OVERLAYS_OFF, [0])]),
            self::context(['language' => self::language(2)]),
            self::context(['language' => self::language(2, LanguageAspect::OVERLAYS_ON_WITH_FLOATING, [1, 0])]),
            self::context(['language' => self::language(2, LanguageAspect::OVERLAYS_MIXED, [1, 0])]),
            self::context(['language' => self::language(1, LanguageAspect::OVERLAYS_ON_WITH_FLOATING, [0]), 'hidePagesIfNotTranslatedByDefault' => true]),
            self::context(['language' => self::language(2, LanguageAspect::OVERLAYS_ON, [1, 'pageNotFound'])]),
        ];
        $live = self::context();
        $calls = [];
        foreach (range(200, 223) as $uid) {
            foreach ($contexts as $context) {
                $calls[] = ['getPage', [$uid, false], $context];
                $calls[] = ['isPageSuitableForLanguage', [['@call' => ['getPage', [$uid, true], $context]], ['@language' => $context['language']]], $context];
            }
            foreach ([$contexts[0], $contexts[4]] as $context) {
                $calls[] = ['getPage_noCheck', [$uid], $context];
            }
            $calls[] = ['isPageSuitableForLanguage', [['@row' => ['pages', $uid]], ['@language' => self::language(0)]], $live];
        }
        $calls[] = ['getPage', [207, false], self::context(['language' => self::language(1), 'groupIds' => [5]])];
        $calls[] = ['getPage', [210, false], self::context(['language' => self::language(1), 'visibility' => self::visibility(true)])];
        foreach ($contexts as $context) {
            $calls[] = ['getMenu', [200], $context];
            $calls[] = ['getMenu', [201], $context];
            $calls[] = ['rootline', [223, ''], $context];
            $calls[] = ['rootline', [222, ''], $context];
            $calls[] = ['getPagesOverlay', [range(201, 210), null], $context];
        }
        $calls[] = ['getPageOverlay', [209, 1], $live];
        $aspects = [
            self::language(1),
            self::language(1, LanguageAspect::OVERLAYS_ON),
            self::language(1, LanguageAspect::OVERLAYS_MIXED, [0]),
            self::language(1, LanguageAspect::OVERLAYS_OFF, [0]),
            self::language(2, LanguageAspect::OVERLAYS_ON_WITH_FLOATING, [1, 0]),
            self::language(2, LanguageAspect::OVERLAYS_MIXED, [1, 0]),
            self::language(2, LanguageAspect::OVERLAYS_OFF, [1, 0]),
            self::language(0),
            self::language(1, LanguageAspect::OVERLAYS_ON_WITH_FLOATING, [], 0),
            self::language(0, LanguageAspect::OVERLAYS_ON_WITH_FLOATING, [], 1),
            self::language(2, LanguageAspect::OVERLAYS_ON, [1, 'pageNotFound']),
        ];
        foreach (range(300, 316) as $uid) {
            foreach ($aspects as $aspect) {
                $calls[] = ['getLanguageOverlay', ['tt_content', ['@row' => ['tt_content', $uid]], null], self::context(['language' => $aspect])];
            }
        }
        foreach ([300, 306, 308, 315] as $uid) {
            foreach ([
                self::context(['language' => self::language(2, LanguageAspect::OVERLAYS_ON_WITH_FLOATING, [1, 0]), 'visibility' => self::visibility(false, true)]),
                self::context(['language' => self::language(1), 'groupIds' => [7]]),
                self::context(['language' => self::language(1), 'visibility' => self::visibility(false, false, true)]),
            ] as $context) {
                $calls[] = ['getLanguageOverlay', ['tt_content', ['@row' => ['tt_content', $uid]], null], $context];
            }
        }
        $calls[] = ['getLanguageOverlay', ['tt_content', ['@row' => ['tt_content', 300]], ['@language' => self::language(2, LanguageAspect::OVERLAYS_MIXED, [1, 0])]], $live];
        foreach ([400, 401, 402, 404] as $uid) {
            foreach ([self::language(1), self::language(2, LanguageAspect::OVERLAYS_MIXED, [1, 0]), self::language(1, LanguageAspect::OVERLAYS_OFF), self::language(0)] as $aspect) {
                $calls[] = ['getLanguageOverlay', ['sys_category', ['@row' => ['sys_category', $uid]], null], self::context(['language' => $aspect])];
            }
        }
        foreach ([500, 501, 502] as $uid) {
            foreach ([self::language(1, LanguageAspect::OVERLAYS_OFF, [0]), self::language(1), self::language(1, LanguageAspect::OVERLAYS_MIXED, [0]), self::language(0)] as $aspect) {
                $calls[] = ['getLanguageOverlay', ['sys_file_metadata', ['@row' => ['sys_file_metadata', $uid]], null], self::context(['language' => $aspect])];
            }
        }
        foreach ([201, 202, 205, 209, 222] as $uid) {
            foreach ([self::language(1), self::language(2, LanguageAspect::OVERLAYS_MIXED, [1, 0]), self::language(1, LanguageAspect::OVERLAYS_OFF, [0]), self::language(2, LanguageAspect::OVERLAYS_OFF)] as $aspect) {
                $calls[] = ['getLanguageOverlay', ['pages', ['@row' => ['pages', $uid]], null], self::context(['language' => $aspect])];
            }
        }
        foreach (range(300, 316) as $uid) {
            foreach ([$live, self::context(['visibility' => self::visibility(false, true)]), self::context(['groupIds' => [7]])] as $context) {
                $calls[] = ['checkRecord', ['tt_content', $uid, true], $context];
            }
            $calls[] = ['checkRecord', ['tt_content', $uid, false], $live];
        }
        foreach ([400, 402] as $uid) {
            $calls[] = ['checkRecord', ['sys_category', $uid, true], $live];
        }
        return $calls;
    }

    private static function visibilityCalls(): array
    {
        $live = self::context();
        $contexts = [
            $live,
            self::context(['visibility' => self::visibility(true)]),
            self::context(['visibility' => self::visibility(false, false, true)]),
            self::context(['groupIds' => [0, -2, 1]]),
            self::context(['groupIds' => [0, -2, 3]]),
            self::context(['groupIds' => [0, -2]]),
            self::context(['groupIds' => [0, -1]]),
            self::context(['visibility' => self::visibility(true, true, true)]),
            self::context(['date' => 1800000001]),
            self::context(['simExecTime' => 1800000060, 'simAccessTime' => 1800000060]),
        ];
        $calls = [];
        foreach (range(600, 626) as $uid) {
            foreach ($contexts as $context) {
                $calls[] = ['getPage', [$uid, false], $context];
            }
            $calls[] = ['getPage', [$uid, true], $live];
            $calls[] = ['checkRecord', ['pages', $uid, true], $live];
            $calls[] = ['rootline', [$uid, ''], $live];
        }
        foreach ($contexts as $context) {
            $calls[] = ['getMenu', [600], $context];
            $calls[] = ['getDescendantPageIdsRecursive', [600, 3, 0, [], false], $context];
            $calls[] = ['getDescendantPageIdsRecursive', [600, 3, 0, [], true], $context];
            $calls[] = ['filterAccessiblePageIds', [range(600, 626), null], $context];
            $calls[] = ['checkIfPageIsHidden', [601, ['@language' => self::language(0)]], $context];
            $calls[] = ['checkIfPageIsHidden', [617, ['@language' => self::language(0)]], $context];
            $calls[] = ['checkIfPageIsHidden', [618, ['@language' => self::language(0)]], $context];
        }
        foreach ([100, 610, 619, 620, 621, 622, 623, 624, 625, 626] as $uid) {
            $calls[] = ['getMountPointInfo', [$uid], $live];
        }
        $calls[] = ['getMountPointInfo', [619], self::context(['enableMountPids' => false])];
        $calls[] = ['getMenu', [600], self::context(['enableMountPids' => false])];
        $calls[] = ['getMenu', [600, '*', 'sorting', '', true, true], $live];
        $calls[] = ['getPageIdsRecursive', [[600, 100], 2], $live];
        foreach ([619, 620, 622, 624, 625] as $uid) {
            $calls[] = ['getDescendantPageIdsRecursive', [$uid, 3, 0, [], false], $live];
        }
        $calls[] = ['getDescendantPageIdsRecursive', [600, 3, 0, [601, 619], false], $live];
        $calls[] = ['getDescendantPageIdsRecursive', [600, 2, 1, [], false], $live];
        foreach (['619-626', '100-619', '600-619'] as $mountPointParameter) {
            $calls[] = ['rootline', [626, $mountPointParameter], $live];
            $calls[] = ['rootline', [101, $mountPointParameter], $live];
        }
        $ids = [100, 101, 102, 105, 201, 211, ...range(600, 626)];
        $containers = [
            ['container' => 'default'],
            ['container' => 'empty', 'add' => [['DocumentTypeExclusion', [[6, 7]]]]],
            ['container' => 'empty', 'add' => [['DocumentTypeExclusion', [199]]]],
            ['container' => 'empty', 'add' => [['DocumentTypeExclusion', [[]]]]],
            ['container' => 'frontend', 'remove' => ['FrontendGroup']],
            ['container' => 'frontend', 'add' => [['DocumentTypeExclusion', [[254, 199]]]]],
            ['container' => 'empty', 'add' => [['RootLevel', [[]]]]],
            ['container' => 'empty', 'add' => [['RootLevel', [['tt_content']]]]],
            ['container' => 'empty', 'add' => [['PageIdList', [['pages'], [600, 100]]]]],
            ['container' => 'empty', 'add' => [['PageIdList', [[], []]]]],
            ['container' => 'empty', 'add' => [['Workspace', [1, true]]]],
            ['container' => 'empty', 'add' => [['Workspace', [0, false]]]],
            ['container' => 'empty', 'add' => [['FrontendGroup', [[1]]], ['StartTime', [1650000000]], ['EndTime', [1650000000]]]],
            ['container' => 'default', 'remove' => ['Hidden', 'Deleted']],
            ['container' => 'default', 'add' => [['Hidden', []]]],
        ];
        foreach ($containers as $container) {
            foreach ([$live, self::context(['visibility' => self::visibility(true, false, true)])] as $context) {
                $calls[] = ['filterAccessiblePageIds', [$ids, ['@restrictions' => $container]], $context];
            }
        }
        return $calls;
    }

    private static function workspaceCalls(): array
    {
        $live = self::context();
        $workspace1 = self::context(['workspace' => 1]);
        $workspace1L1 = self::context(['workspace' => 1, 'language' => self::language(1)]);
        $workspace1L1Mixed = self::context(['workspace' => 1, 'language' => self::language(1, LanguageAspect::OVERLAYS_MIXED, [0])]);
        $workspace1Hidden = self::context(['workspace' => 1, 'visibility' => self::visibility(true, true)]);
        $workspace2 = self::context(['workspace' => 2]);
        $calls = [];
        $uids = [700, 701, 702, 703, 704, 705, 706, 707, 708, 709, 711, 712, 713, 751, 752, 753, 755, 756, 758, 759, 761, 762, 770];
        foreach ($uids as $uid) {
            foreach ([$live, $workspace1, $workspace1L1, $workspace2, $workspace1Hidden] as $context) {
                $calls[] = ['getPage', [$uid, false], $context];
            }
            foreach ([$workspace1, $workspace1L1] as $context) {
                $calls[] = ['getPage_noCheck', [$uid], $context];
            }
            foreach ([$live, $workspace1, $workspace1L1, $workspace2] as $context) {
                $calls[] = ['rootline', [$uid, ''], $context];
            }
            foreach ([[false, false], [true, false], [false, true]] as [$unsetMovePointers, $bypassEnableFieldsCheck]) {
                $calls[] = ['versionOL', ['pages', ['@row' => ['pages', $uid]], $unsetMovePointers, $bypassEnableFieldsCheck], $workspace1];
            }
            foreach ([$workspace1, $workspace2] as $context) {
                $calls[] = ['getWorkspaceVersionOfRecord', ['pages', ['@row' => ['pages', $uid]], false], $context];
            }
            $calls[] = ['getMountPointInfo', [$uid], $workspace1];
        }
        foreach ([$live, $workspace1, $workspace1L1, $workspace1L1Mixed, $workspace2, $workspace1Hidden] as $context) {
            $calls[] = ['getMenu', [700], $context];
            $calls[] = ['getMenu', [707], $context];
            $calls[] = ['getMenu', [[700, 707]], $context];
            $calls[] = ['getMenu', [702], $context];
            $calls[] = ['getDescendantPageIdsRecursive', [700, 3, 0, [], false], $context];
            $calls[] = ['filterAccessiblePageIds', [$uids, null], $context];
            $calls[] = ['getPagesOverlay', [[701, 702, 706], 1], $context];
        }
        foreach ([800, 801, 802, 803, 804, 805, 806, 807, 808, 809, 850, 851, 852, 853, 854, 857] as $uid) {
            $calls[] = ['versionOL', ['tt_content', ['@row' => ['tt_content', $uid]], false, false], $workspace1];
            $calls[] = ['versionOL', ['tt_content', ['@row' => ['tt_content', $uid]], true, false], $workspace1];
            foreach ([$live, $workspace1, $workspace1L1, $workspace1Hidden] as $context) {
                $calls[] = ['checkRecord', ['tt_content', $uid, true], $context];
            }
        }
        foreach ([800, 802, 806, 808] as $uid) {
            foreach ([$workspace1L1, $workspace1L1Mixed, self::context(['workspace' => 1, 'language' => self::language(1, LanguageAspect::OVERLAYS_ON)]), self::context(['language' => self::language(1)])] as $context) {
                $calls[] = ['getLanguageOverlay', ['tt_content', ['@call' => ['versionOL', ['tt_content', ['@row' => ['tt_content', $uid]], false, false], $context]], null], $context];
            }
        }
        return $calls;
    }

    private static function deepTreeCalls(): array
    {
        $live = self::context();
        $workspace = self::context(['workspace' => 1]);
        $calls = [];
        foreach ([20000, 20001, 20100, 20101, 20200, 20201, 20300, 20301] as $uid) {
            foreach ([$live, $workspace] as $context) {
                $calls[] = ['rootline', [$uid, ''], $context];
            }
        }
        $calls[] = ['getPageIdsRecursive', [[20000], 5], $live];
        $calls[] = ['getDescendantPageIdsRecursive', [20090, 200, 0, [], false], $live];
        $calls[] = ['getDescendantPageIdsRecursive', [20300, 3, 0, [], false], $live];
        $calls[] = ['getMenu', [20300], $live];
        return $calls;
    }

    private static function relationCalls(): array
    {
        $calls = [];
        $contexts = [
            self::context(),
            self::context(['language' => self::language(1)]),
            self::context(['workspace' => 2]),
            self::context(['workspace' => 2, 'language' => self::language(1)]),
            self::context(['visibility' => self::visibility(false, true, true)]),
            self::context(['date' => 1713132000]),
        ];
        foreach ([2001, 2002, 2011, 2021, 2022, 2031, 2032, 2041, 2042, 2043, 3010, 3021, 3030, 3041, 3051, 4010, 4021, 4041, 4051, 4062, 5010, 6010] as $uid) {
            foreach ($contexts as $context) {
                $calls[] = ['rootline', [$uid, ''], $context];
            }
        }
        return $calls;
    }

    private static function context(array $overrides = []): array
    {
        return array_replace([
            'workspace' => 0,
            'language' => self::language(0),
            'visibility' => self::visibility(),
            'date' => self::TIME,
            'groupIds' => [],
            'simExecTime' => self::TIME,
            'simAccessTime' => self::TIME - self::TIME % 60,
            'enableMountPids' => true,
            'hidePagesIfNotTranslatedByDefault' => false,
        ], $overrides);
    }

    private static function language(int $id, string $overlayType = LanguageAspect::OVERLAYS_ON_WITH_FLOATING, array $fallbackChain = [], ?int $contentId = null): array
    {
        return ['id' => $id, 'contentId' => $contentId, 'overlayType' => $overlayType, 'fallbackChain' => $fallbackChain];
    }

    private static function visibility(bool $hiddenPages = false, bool $hiddenContent = false, bool $scheduled = false): array
    {
        return [
            'includeHiddenPages' => $hiddenPages,
            'includeHiddenContent' => $hiddenContent,
            'includeDeletedRecords' => false,
            'includeScheduledRecords' => $scheduled,
        ];
    }

    private function invoke(string $method, array $args, array $context): array
    {
        $this->prepare($context);
        $contextObject = self::createContext($context);
        $values = [];
        $recordedArgs = [];
        foreach ($args as $arg) {
            [$values[], $recordedArgs[]] = $this->resolve($arg, $contextObject);
        }
        $this->prepare($context);
        try {
            $result = self::encode($this->call($method, $values, $contextObject));
        } catch (\Exception $e) {
            $result = ['exception' => $e->getCode()];
        }
        return ['method' => $method, 'args' => $recordedArgs, 'context' => $context, 'result' => $result];
    }

    /**
     * Globals of the call and empty caches, so that every call starts like a new request.
     */
    private function prepare(array $context): void
    {
        $GLOBALS['EXEC_TIME'] = $GLOBALS['SIM_EXEC_TIME'] = $context['simExecTime'];
        $GLOBALS['ACCESS_TIME'] = $GLOBALS['SIM_ACCESS_TIME'] = $context['simAccessTime'];
        $GLOBALS['TYPO3_CONF_VARS']['FE']['enable_mount_pids'] = $context['enableMountPids'];
        $GLOBALS['TYPO3_CONF_VARS']['FE']['hidePagesIfNotTranslatedByDefault'] = $context['hidePagesIfNotTranslatedByDefault'];
        $cacheManager = $this->get(CacheManager::class);
        $cacheManager->getCache('runtime')->flush();
        $cacheManager->getCache('rootline')->flush();
    }

    /**
     * @return array{0: mixed, 1: mixed} The argument value and how it is recorded
     */
    private function resolve(mixed $arg, Context $context): array
    {
        if (is_array($arg) && count($arg) === 1 && is_string(array_key_first($arg)) && str_starts_with(array_key_first($arg), '@')) {
            $spec = reset($arg);
            switch (array_key_first($arg)) {
                case '@row':
                    $row = $this->rawRow(...$spec);
                    return [$row, self::encode($row)];
                case '@language':
                    return [self::languageAspect($spec), ['language' => $spec]];
                case '@restrictions':
                    return [$this->restrictionContainer($spec, $context), ['restrictions' => $spec]];
                case '@call':
                    [$method, $args, $callContext] = $spec;
                    $this->prepare($callContext);
                    $callContextObject = self::createContext($callContext);
                    $values = [];
                    foreach ($args as $callArg) {
                        $values[] = $this->resolve($callArg, $callContextObject)[0];
                    }
                    $this->prepare($callContext);
                    $value = $this->call($method, $values, $callContextObject);
                    return [$value, self::encode($value)];
            }
        }
        if (is_array($arg)) {
            $value = [];
            $recorded = [];
            foreach ($arg as $key => $item) {
                [$value[$key], $recordedItem] = $this->resolve($item, $context);
                $recorded[] = [$key, $recordedItem];
            }
            return [$value, ['a' => $recorded]];
        }
        return [$arg, $arg];
    }

    private function call(string $method, array $args, Context $context): mixed
    {
        $repository = GeneralUtility::makeInstance(PageRepository::class, $context);
        switch ($method) {
            case 'rootline':
                return (new RootlineUtility($args[0], $args[1], $context))->get();
            case 'versionOL':
                $row = $args[1];
                $repository->versionOL($args[0], $row, $args[2], $args[3]);
                return $row;
            case 'getDefaultConstraints':
                return array_map(strval(...), $repository->getDefaultConstraints(...$args));
            default:
                return $repository->$method(...$args);
        }
    }

    private static function createContext(array $spec): Context
    {
        $context = new Context();
        $context->setAspect('workspace', new WorkspaceAspect($spec['workspace']));
        $context->setAspect('language', self::languageAspect($spec['language']));
        $visibility = $spec['visibility'];
        $context->setAspect('visibility', new VisibilityAspect(
            $visibility['includeHiddenPages'],
            $visibility['includeHiddenContent'],
            $visibility['includeDeletedRecords'],
            $visibility['includeScheduledRecords'],
        ));
        $context->setAspect('date', new DateTimeAspect(DateTimeFactory::createFromTimestamp($spec['date'])));
        $context->setAspect('frontend.user', new UserAspect(null, $spec['groupIds']));
        return $context;
    }

    private static function languageAspect(array $spec): LanguageAspect
    {
        return new LanguageAspect($spec['id'], $spec['contentId'], $spec['overlayType'], $spec['fallbackChain']);
    }

    private function restrictionContainer(array $spec, Context $context): QueryRestrictionContainerInterface
    {
        $container = match ($spec['container']) {
            'frontend' => GeneralUtility::makeInstance(FrontendRestrictionContainer::class, $context),
            'default' => GeneralUtility::makeInstance(DefaultRestrictionContainer::class),
            'empty' => GeneralUtility::makeInstance(DefaultRestrictionContainer::class)->removeAll(),
        };
        foreach ($spec['remove'] ?? [] as $type) {
            $container->removeByType(self::RESTRICTIONS[$type]);
        }
        foreach ($spec['add'] ?? [] as [$type, $arguments]) {
            $class = self::RESTRICTIONS[$type];
            $container->add(new $class(...$arguments));
        }
        return $container;
    }

    private function rawRow(string $table, int $uid): array|false
    {
        $queryBuilder = $this->get(ConnectionPool::class)->getQueryBuilderForTable($table);
        $queryBuilder->getRestrictions()->removeAll();
        return $queryBuilder->select('*')
            ->from($table)
            ->where($queryBuilder->expr()->eq('uid', $queryBuilder->createNamedParameter($uid, Connection::PARAM_INT)))
            ->executeQuery()
            ->fetchAssociative();
    }

    /**
     * PHP values with key order and types: arrays as key/value pairs, `Page` objects as their
     * properties plus special properties.
     */
    private static function encode(mixed $value): mixed
    {
        if (is_array($value)) {
            $pairs = [];
            foreach ($value as $key => $item) {
                $pairs[] = [$key, self::encode($item)];
            }
            return ['a' => $pairs];
        }
        if ($value instanceof Page) {
            $special = [];
            foreach (self::SPECIAL_PAGE_PROPERTIES as $name) {
                if ($value->has($name)) {
                    $special[] = [$name, self::encode($value->get($name))];
                }
            }
            return ['page' => self::encode($value->toArray())['a'], 'special' => $special];
        }
        if (is_object($value)) {
            throw new \RuntimeException('Cannot record ' . get_class($value), 1765300000);
        }
        return $value;
    }

    private function environment(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $tables = implode(', ', array_map($connection->quote(...), self::TABLES));
        $schema = $connection
            ->executeQuery('SELECT sql FROM sqlite_master WHERE tbl_name IN (' . $tables . ') AND sql IS NOT NULL ORDER BY rowid')
            ->fetchFirstColumn();
        $tca = [];
        foreach (self::TCA_TABLES as $table) {
            $tca[$table] = [
                'ctrl' => $GLOBALS['TCA'][$table]['ctrl'],
                'columns' => array_map(static fn(array $column): array => ['config' => $column['config'] ?? []], $GLOBALS['TCA'][$table]['columns'] ?? []),
            ];
        }
        return [
            'schema' => $schema,
            'tca' => $tca,
            'pagesColumns' => $connection->getSchemaInformation()->listTableColumnNames('pages'),
        ];
    }

    private function allRows(string $table): array
    {
        return $this->get(ConnectionPool::class)->getConnectionForTable($table)
            ->executeQuery('SELECT * FROM ' . $table . ' ORDER BY rowid')
            ->fetchAllAssociative();
    }
}
