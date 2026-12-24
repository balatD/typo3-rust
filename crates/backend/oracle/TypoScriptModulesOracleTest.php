<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records the TypoScript modules (`web_ts` of EXT:tstemplate) and the page TSconfig modules
 * (`pagetsconfig`): overviews, trees, sources, conditions switched on for the preview, editing
 * values and constants, creating records, together with `sys_template`, the history and the pages
 * of the frontend afterwards, for an administrator and for users who may not open the modules.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/TypoScriptModulesOracleTest.php
 */
final class TypoScriptModulesOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'typoscript-modules.json';

    protected array $coreExtensionsToLoad = ['tstemplate'];

    protected array $testExtensionsToLoad = ['crates/backend/oracle/TypoScriptFixtures/Extensions/rust_oracle_tstemplate'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust TypoScript',
            'caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]],
        ],
        'FE' => ['defaultTypoScript_constants' => 'globals.constant = 1'],
    ];

    private const SITE_FILES = [
        'typo3conf/sites/sets/setup.typoscript' => "# Setup of the site\npage.20 = TEXT\npage.20.value = {\$set.text}\n[page[\"uid\"] == 21]\n  page.21 = TEXT\n[end]\n",
        'typo3conf/sites/sets/constants.typoscript' => "site.file = 1\n",
        'typo3conf/sites/sets/page.tsconfig' => "mod.oracle.site = {\$set.number}\nmod.oracle.site {\n",
        'typo3conf/sites/modules/settings.yaml' => "site:\n  text: From the settings\n  number: 3\n  flag: false\n",
    ];

    private const ACTIVE = '/typoscript/active';
    private const ANALYZER = '/web/typoscript/analyzer';
    private const EDITOR = '/web/typoscript/constant-editor';
    private const INFO = '/web/typoscript/overview';
    private const RECORDS = '/web/typoscript/records-overview';

    /**
     * The identifier of an include or object by the positions of its parents.
     */
    private static function identifier(string $root, int ...$positions): string
    {
        $identifier = hash('xxh3', $root);
        foreach ($positions as $position) {
            $identifier = hash('xxh3', $identifier . $position);
        }
        return $identifier;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $start = static fn(string $username): array => [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['body' => [
                'login_status' => 'login',
                'username' => $username,
                'p_field' => '',
                'userident' => self::PASSWORD,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ]]],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]],
        ];
        $module = static fn(string $path, string $query = '', ?array $body = null, string $token = ''): array => [
            $body === null ? 'GET' : 'POST',
            $https . '/typo3/module' . $path . '?token=' . ($token !== '' ? $token : '{token:/typo3/module' . $path . '}') . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body !== null ? ['body' => $body] : []),
        ];
        $home = ['GET', $https . '/', ['headers' => []]];
        $sub = ['GET', $https . '/sub', ['headers' => []]];
        // brings the tokens of all sub modules
        $typoScript = [...$start('admin'), $module('/web/ts', 'id=1')];
        $tsConfig = [...$start('admin'), $module('/pagetsconfig', 'id=1')];

        yield 'records' => [[
            ...$typoScript,
            $module(self::RECORDS),
            $module(self::RECORDS, 'id=0'),
            $module(self::RECORDS, 'id=3'),
            $module(self::RECORDS, 'id=5'),
            $module(self::RECORDS, 'id=6'),
            $module(self::RECORDS, 'id=7'),
            $module(self::RECORDS, 'id=8'),
            $module(self::RECORDS, 'id=999'),
            $module(self::RECORDS, 'id=-1'),
            $module(self::RECORDS, 'id=text'),
        ]];

        yield 'info and creating records' => [[
            ...$typoScript,
            $home,
            $module(self::INFO),
            $module(self::INFO, 'id=1'),
            $module(self::INFO, 'id=1&selectedTemplate=3'),
            $module(self::INFO, 'id=1', ['selectedTemplate' => '2']),
            $module(self::INFO, 'id=1'),
            $module(self::INFO, 'id=1&selectedTemplate=4'),
            $module(self::INFO, 'id=1&selectedTemplatePerPage%5B1%5D=3'),
            $module(self::INFO, 'id=5'),
            $module(self::INFO, 'id=5&selectedTemplate=6'),
            $module(self::INFO, 'id=5&selectedTemplate=7'),
            $module(self::INFO, 'id=6'),
            $module(self::INFO, 'id=9'),
            $module(self::INFO, 'id=10'),
            $module(self::INFO, 'id=20'),
            $module(self::INFO, 'id=21'),
            $module('/web/ts', 'id=2'),
            $module(self::INFO, 'id=3'),
            $module(self::INFO, 'id=3&action=createExtensionTemplate'),
            $module(self::INFO, 'id=3', ['action' => 'unknown']),
            $module(self::INFO, 'id=0', ['action' => 'createExtensionTemplate']),
            $module(self::INFO, 'id=3', ['action' => 'createExtensionTemplate']),
            $module(self::INFO, 'id=3'),
            $module(self::INFO, 'id=4', ['action' => 'createNewWebsiteTemplate']),
            $module(self::INFO, 'id=4'),
            $module(self::INFO, 'id=6', ['action' => 'createNewWebsiteTemplate']),
            $module(self::INFO, 'id=1', ['action' => 'createNewWebsiteTemplate']),
            $home,
            $module(self::RECORDS, 'id=1'),
        ]];

        $constants = 'constants tstemplate includes';
        $setup = 'setup tstemplate includes';
        $source = static fn(string $action, int $page, string $type, string $identifier): array => $module(
            self::ANALYZER . '/' . $action,
            'id=' . $page . '&includeType=' . $type . '&identifier=' . $identifier
        );
        yield 'analyzer' => [[
            ...$typoScript,
            $module(self::ANALYZER),
            $module(self::ANALYZER, 'id=1'),
            $source('source', 1, 'constants', self::identifier($constants, 0)),
            $source('source', 1, 'constants', self::identifier($constants, 0, 0)),
            $source('source', 1, 'constants', self::identifier($constants, 0, 1)),
            $source('source', 1, 'constants', self::identifier($constants, 0, 2)),
            $source('source', 1, 'constants', self::identifier($constants, 0, 2, 0)),
            $source('source', 1, 'setup', self::identifier($setup, 0)),
            $source('source', 1, 'setup', self::identifier($setup, 0, 0, 0)),
            $source('source', 1, 'setup', self::identifier($setup, 0, 0, 0, 0)),
            $source('source', 1, 'setup', self::identifier($setup, 0, 2)),
            $source('source', 1, 'setup', self::identifier($setup)),
            // the identifiers of the other tree, another page and invented ones
            $source('source', 1, 'setup', self::identifier($constants, 0)),
            $source('source', 2, 'setup', self::identifier($setup, 0, 0, 0, 5)),
            $source('source', 3, 'setup', self::identifier($setup, 1)),
            $source('source', 1, 'setup', 'EXT:rust_oracle_tstemplate/Configuration/page.tsconfig'),
            $source('source', 1, 'setup', ''),
            $source('source', 1, 'other', self::identifier($setup, 0)),
            $source('source', 0, 'setup', self::identifier($setup, 0)),
            $module(self::ANALYZER . '/source', 'id=1&includeType=setup'),
            $module(self::ANALYZER . '/source', 'id=1&identifier=x'),
            $source('source', 6, 'setup', self::identifier($setup, 0)),
            $source('sourceWithIncludes', 1, 'constants', self::identifier($constants, 0)),
            $source('sourceWithIncludes', 1, 'constants', self::identifier($constants, 0, 2)),
            $source('sourceWithIncludes', 1, 'setup', self::identifier($setup, 0, 0)),
            $source('sourceWithIncludes', 1, 'setup', self::identifier($setup, 0, 0, 0)),
            $source('sourceWithIncludes', 1, 'setup', self::identifier($setup, 0, 0, 0, 1)),
            $source('sourceWithIncludes', 1, 'setup', self::identifier($setup, 0, 2)),
            $source('sourceWithIncludes', 1, 'setup', self::identifier($setup, 0, 3)),
            $source('sourceWithIncludes', 1, 'setup', self::identifier($setup)),
            $source('sourceWithIncludes', 1, 'setup', ''),
            $source('sourceWithIncludes', 1, 'setup', 'unknown'),
            $source('sourceWithIncludes', 1, 'other', 'unknown'),
            $source('sourceWithIncludes', 0, 'setup', 'unknown'),
            $module(self::ANALYZER, 'id=1', ['selectedTemplate' => '3']),
            $source('source', 1, 'setup', self::identifier($setup, 0)),
            $source('sourceWithIncludes', 1, 'setup', self::identifier($setup, 0)),
            $module(self::ANALYZER, 'id=1', ['selectedTemplate' => '2']),
            $module(self::ANALYZER, 'id=1', ['selectedTemplate' => '4']),
            $module(self::ANALYZER, 'id=2'),
            $module(self::ANALYZER, 'id=3'),
            $module(self::ANALYZER, 'id=5'),
            $module(self::ANALYZER, 'id=6'),
            $module(self::ANALYZER, 'id=10'),
            $module(self::ANALYZER, 'id=20'),
            $source('source', 20, 'setup', self::identifier($setup, 0)),
            $source('source', 20, 'setup', self::identifier($setup, 0, 0)),
            $source('source', 20, 'setup', self::identifier($setup, 0, 0, 0)),
            $source('sourceWithIncludes', 20, 'constants', self::identifier($constants, 0)),
            $module(self::ANALYZER, 'id=21'),
            // scheduled and expired records
            $module(self::ANALYZER, 'id=5', ['selectedTemplate' => '6']),
            $module(self::ANALYZER, 'id=5', ['selectedTemplate' => '7']),
            // the root page of a site below another one: only the sources go beyond it
            $module(self::ANALYZER, 'id=22'),
            $source('source', 22, 'setup', self::identifier($setup, 1)),
            $source('sourceWithIncludes', 22, 'setup', self::identifier($setup, 1)),
            $source('sourceWithIncludes', 21, 'setup', self::identifier($setup, 1)),
        ]];

        $condition = static fn(string $condition): string => sha1($condition);
        $toggled = 'traverse(page, "uid") == ';
        $edit = static fn(int $page, string $type, string $identifier): array => $module(
            self::ACTIVE . '/edit',
            'id=' . $page . '&type=' . $type . '&nodeIdentifier=' . $identifier
        );
        $update = static fn(array $body, string $query = 'id=1'): array => $module(self::ACTIVE . '/update', $query, $body);
        yield 'active' => [[
            ...$typoScript,
            $home,
            $module(self::ACTIVE),
            $module(self::ACTIVE, 'id=1'),
            $module(self::ACTIVE, 'id=1', ['setupConditions' => [
                $condition($toggled . '7') => '1',
                $condition('backend.user.isLoggedIn') => '0',
                $condition('unknown') => '1',
            ]]),
            $home,
            $module(self::ACTIVE, 'id=1'),
            $module(self::ACTIVE, 'id=1', ['constantConditions' => [$condition('backend.user.isLoggedIn') => '1']]),
            $module(self::ACTIVE, 'id=1', ['setupConditions' => [$condition('backend.user.isLoggedIn') => '1']]),
            $home,
            $module(self::ACTIVE, 'id=2'),
            $edit(1, 'setup', self::identifier('TypoScript setup', 1)),
            $edit(1, 'setup', self::identifier('TypoScript setup', 1, 2, 0)),
            // the edit form only reads the conditions the user switched on
            $module(self::ACTIVE . '/edit', 'id=1&type=setup&nodeIdentifier=' . self::identifier('TypoScript setup', 1), [
                'setupConditions' => [$condition('backend.user.isLoggedIn') => '0'],
            ]),
            $module(self::ACTIVE, 'id=1', ['setupConditions' => [$condition('backend.user.isLoggedIn') => '0', $condition($toggled . '7') => 'x']]),
            $module(self::ACTIVE, 'id=1', ['constantConditions' => 'text']),
            $module(self::ACTIVE, 'id=1', ['displayComments' => '0']),
            $module(self::ACTIVE, 'id=1', ['displayConstantSubstitutions' => '0']),
            $module(self::ACTIVE, 'id=1', ['sortAlphabetically' => '0']),
            $module(self::ACTIVE, 'id=1&sortAlphabetically=1'),
            $module(self::ACTIVE, 'id=1', ['selectedTemplate' => '3']),
            $module(self::ACTIVE, 'id=1', ['selectedTemplate' => '2']),
            $module(self::ACTIVE, 'id=3'),
            $module(self::ACTIVE, 'id=6'),
            $module(self::ACTIVE, 'id=10'),
            $module(self::ACTIVE, 'id=20'),
            $module(self::ACTIVE, 'id=21'),
        ]];

        yield 'editing values' => [[
            ...$typoScript,
            $module(self::ACTIVE, 'id=1'),
            $home,
            $sub,
            $edit(1, 'constant', self::identifier('TypoScript constants', 1)),
            $edit(1, 'constant', self::identifier('TypoScript constants', 1, 0)),
            $edit(1, 'constant', self::identifier('TypoScript constants', 1, 20)),
            $edit(1, 'setup', self::identifier('TypoScript setup', 1, 1)),
            $edit(1, 'setup', self::identifier('TypoScript setup', 1, 4)),
            $edit(1, 'setup', self::identifier('TypoScript setup')),
            $edit(1, 'setup', self::identifier('TypoScript constants', 1, 0)),
            $edit(1, 'setup', 'unknown'),
            $edit(1, 'setup', ''),
            $edit(1, 'other', self::identifier('TypoScript setup', 1)),
            $edit(0, 'setup', self::identifier('TypoScript setup', 1)),
            $edit(6, 'setup', self::identifier('TypoScript setup', 1)),
            $edit(3, 'setup', self::identifier('TypoScript setup', 1)),
            $edit(20, 'setup', self::identifier('TypoScript setup', 0)),
            $edit(1, 'constant', self::identifier('TypoScript constants', 1, 0)),
            $update(['pageUid' => '1', 'type' => 'constant', 'currentObjectPath' => 'oracle.text', 'value' => ' Changed <b>text</b> ', 'updateValue' => 'Update']),
            $module(self::ACTIVE, 'id=1'),
            $home,
            $sub,
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'childName' => 'wrap', 'childValue' => ' <i>|</i> ', 'addChild' => 'Add']),
            $home,
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'childName' => 'a.b', 'childValue' => '1', 'addChild' => 'Add']),
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'childName' => 'a b', 'childValue' => '1', 'addChild' => 'Add']),
            $module(self::ACTIVE, 'id=1'),
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'childName' => ' 1', 'childValue' => '1', 'addChild' => 'Add']),
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'childName' => 'a\\.b', 'addChild' => 'Add']),
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'childName' => '', 'addChild' => 'Add']),
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'clear' => 'Clear', 'value' => 'x']),
            $home,
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20']),
            $update(['pageUid' => '1', 'type' => 'other', 'currentObjectPath' => 'page.20', 'clear' => 'Clear']),
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => '', 'clear' => 'Clear']),
            $update(['type' => 'setup', 'currentObjectPath' => 'page.20', 'clear' => 'Clear']),
            $update(['pageUid' => '3', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'clear' => 'Clear']),
            $update(['pageUid' => '20', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'clear' => 'Clear'], 'id=20'),
            $module(self::ACTIVE, 'id=2'),
            $module(self::ACTIVE, 'id=1', ['selectedTemplate' => '3']),
            $update(['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.60', 'value' => 'second', 'updateValue' => 'Update']),
            $update(['pageUid' => '2', 'type' => 'constant', 'currentObjectPath' => 'oracle.text', 'updateValue' => 'Update'], ''),
            $sub,
        ]];

        yield 'cached pages' => [[
            $home,
            $sub,
            $sub,
            ...$typoScript,
            $module(self::ACTIVE, 'id=1'),
            $edit(5, 'setup', self::identifier('TypoScript setup')),
            // the cache identifier of /sub does not know the record its template is based on
            $module(self::ACTIVE, 'id=5', ['selectedTemplate' => '12']),
            $update(['pageUid' => '5', 'type' => 'setup', 'currentObjectPath' => 'page.90.value', 'value' => 'shared and changed', 'updateValue' => 'Update'], 'id=5'),
            ['GET', $https . '/typo3/logout?token={token:/typo3/logout}', ['headers' => ['Referer' => $https . '/typo3/main']]],
            $home,
            $sub,
        ]];

        $save = static fn(int $page, array $data, ?array $check = null): array => $module(self::EDITOR, 'id=' . $page, [
            '_savedok' => '1',
            'data' => $data,
            'check' => $check ?? array_map(static fn(): string => 'checked', $data),
        ]);
        yield 'constant editor' => [[
            ...$typoScript,
            $home,
            $sub,
            $module(self::EDITOR),
            $module(self::EDITOR, 'id=1'),
            $module(self::EDITOR, 'id=1', ['selectedCategory' => 'named']),
            $module(self::EDITOR, 'id=1', ['selectedCategory' => 'unknown']),
            $module(self::EDITOR, 'id=1&selectedCategory=basic'),
            $module(self::EDITOR, 'id=1', ['selectedCategory' => 'new category']),
            $module(self::EDITOR, 'id=1', ['selectedCategory' => 'oracle']),
            $save(1, [
                'oracle.text' => ' Saved ',
                'oracle.color' => '#a1b2c3d4',
                'oracle.flag' => '0',
                'oracle.flagWithValue' => 'yes',
                'oracle.positive' => '-3',
                'oracle.positiveRange' => '99',
                'oracle.positiveMinimum' => '1',
                'oracle.range' => '99',
                'oracle.negativeRange' => '-99',
                'oracle.minimum' => '1',
                'oracle.wrap' => ['left' => '<p>', 'right' => '</p>'],
                'oracle.offset' => ['5', '', ''],
                'oracle.offsetWithLabels' => ['', '', ''],
                'oracle.options' => 'save',
                'oracle.comment' => '1',
                'oracle.unknown' => 'x = y',
                'oracle.hidden' => 'not a constant',
                'unknown.constant' => 'x',
            ]),
            $module(self::EDITOR, 'id=1'),
            $home,
            $sub,
            $save(1, [
                'oracle.text' => '',
                'oracle.color' => 'zz',
                'oracle.flag' => '1',
                'oracle.wrap' => ['left' => '', 'right' => ''],
                'oracle.positive' => 'text',
                'oracle.comment' => '0',
            ]),
            $save(1, ['named' => 'abc', 'oracle.color' => '']),
            $save(1, ['named' => 'ab', 'oracle.color' => '#12345']),
            $save(1, ['oracle.text' => 'x', 'oracle.positive' => '1', 'oracle.color' => 'x', 'oracle.range' => '1'], ['oracle.color' => 'checked', 'oracle.range' => 'x']),
            $save(1, ['oracle.flag' => '1'], ['oracle.flag' => 'checked']),
            $save(1, ['oracle.text' => 'unchanged'], ['oracle.text' => '']),
            $save(1, []),
            $module(self::EDITOR, 'id=1', ['_savedok' => '1']),
            $module(self::EDITOR, 'id=1', ['_savedok' => '0', 'data' => ['oracle.text' => 'x'], 'check' => ['oracle.text' => 'checked']]),
            $save(1, ['oracle.text' => ['array']]),
            $module(self::EDITOR, 'id=1', ['selectedTemplate' => '3']),
            $save(1, ['oracle.text' => 'In the second template']),
            $save(1, ['oracle.text' => 'x'], []),
            $module(self::EDITOR, 'id=1'),
            $module(self::EDITOR, 'id=2'),
            $save(2, ['oracle.text' => 'x'], []),
            $save(2, ['oracle.text' => 'Sub again']),
            $sub,
            $module(self::EDITOR, 'id=3'),
            $save(3, ['oracle.text' => 'x']),
            $module(self::EDITOR, 'id=3', ['action' => 'createExtensionTemplate']),
            $module(self::EDITOR, 'id=3'),
            $module(self::EDITOR, 'id=6'),
            $module(self::EDITOR, 'id=9'),
            $module(self::EDITOR, 'id=10'),
            $module(self::EDITOR, 'id=20'),
            $save(20, ['set.constant' => 'x']),
            $module(self::EDITOR, 'id=21'),
            $module(self::EDITOR, 'id=22', ['action' => 'createNewWebsiteTemplate']),
            $module(self::EDITOR, 'id=22'),
        ]];

        $constants = 'pageTsConfig-siteSettingsTree';
        $setup = 'pageTsConfig-pageTsConfigTree';
        $includes = '/pagetsconfig/includes';
        $source = static fn(string $action, int $page, string $type, string $identifier): array => $module(
            $includes . '/' . $action,
            'id=' . $page . '&includeType=' . $type . '&identifier=' . $identifier
        );
        $condition = static fn(string $condition): string => hash('xxh3', $condition);
        $pageTsConfig = [
            $module('/pagetsconfig/records'),
            $module('/pagetsconfig/records', 'id=4'),
            $module('/pagetsconfig/records', 'id=6'),
            $module($includes),
            $module($includes, 'id=1'),
            $module($includes, 'id=4'),
            $module($includes, 'id=6'),
            $module($includes, 'id=10'),
            $module($includes, 'id=20'),
            $module($includes, 'id=21'),
            $source('source', 1, 'constants', self::identifier($constants, 0)),
            $source('source', 1, 'constants', self::identifier($constants)),
            $source('source', 10, 'constants', self::identifier($constants, 0)),
            ...array_map(static fn(int $position): array => $source('source', 4, 'setup', self::identifier($setup, $position)), range(0, 5)),
            $source('source', 4, 'setup', self::identifier($setup, 1, 1)),
            $source('source', 1, 'setup', self::identifier($setup, 4)),
            $source('source', 4, 'setup', '/etc/passwd'),
            $source('source', 0, 'setup', self::identifier($setup, 0)),
            $source('source', 4, 'other', self::identifier($setup, 0)),
            $module($includes . '/source', 'id=4&includeType=setup'),
            $source('sourceWithIncludes', 4, 'constants', self::identifier($constants, 0)),
            $source('sourceWithIncludes', 10, 'constants', self::identifier($constants, 0)),
            $source('sourceWithIncludes', 4, 'setup', self::identifier($setup, 0)),
            $source('sourceWithIncludes', 4, 'setup', self::identifier($setup, 1)),
            $source('sourceWithIncludes', 4, 'setup', self::identifier($setup, 3)),
            $source('sourceWithIncludes', 4, 'setup', ''),
            $source('sourceWithIncludes', 4, 'setup', 'unknown'),
            $source('sourceWithIncludes', 0, 'setup', 'unknown'),
            $source('sourceWithIncludes', 21, 'setup', self::identifier($setup)),
            $module('/pagetsconfig/active'),
            $module('/pagetsconfig/active', 'id=1'),
            $module('/pagetsconfig/active', 'id=1', ['pageTsConfigConditions' => [$condition('3 == 3 && page["uid"] == 1') => '1', $condition('x') => '1']]),
            $module('/pagetsconfig/active', 'id=4'),
            $module('/pagetsconfig/active', 'id=4', ['pageTsConfigConditions' => [$condition('page["uid"] == 3') => '1']]),
            $module('/pagetsconfig/active', 'id=4', ['pageTsConfigConditions' => [$condition('page["uid"] == 4') => '1', $condition('page["uid"] == 3') => '0']]),
            $module('/pagetsconfig/active', 'id=4', ['displayComments' => '0']),
            $module('/pagetsconfig/active', 'id=4', ['sortAlphabetically' => '0']),
            $module('/pagetsconfig/active', 'id=4', ['displayConstantSubstitutions' => '0']),
            $module('/pagetsconfig/active', 'id=4', ['id' => '1']),
            $module('/pagetsconfig/active', 'id=6'),
            $module('/pagetsconfig/active', 'id=10'),
            $module('/pagetsconfig/active', 'id=21'),
            $module('/pagetsconfig', 'id=1'),
        ];
        yield 'page TSconfig' => [[...$tsConfig, ...$pageTsConfig]];
        yield 'page TSconfig with user TSconfig' => [[
            ...$tsConfig,
            $module($includes, 'id=1'),
            $source('source', 1, 'setup', self::identifier($setup, 2)),
            $source('source', 1, 'setup', self::identifier($setup, 3)),
            $source('sourceWithIncludes', 1, 'setup', self::identifier($setup, 3)),
            $module('/pagetsconfig/active', 'id=1'),
        ], ['admin' => "page.mod.oracle.home = changed\npage.mod.oracle.a\\.b = dotted\npage.mod.oracle.text (\n  one\n  two\n)\noptions.pageTree.showPageIdWithTitle = 1"]];

        yield 'tokens and methods' => [[
            ...$typoScript,
            $module(self::ACTIVE, 'id=1'),
            ...array_map(
                static fn(string $path): array => $module($path, 'id=1', null, 'wrong'),
                [self::RECORDS, self::EDITOR, self::INFO, self::ACTIVE, self::ANALYZER, self::ANALYZER . '/source', $includes]
            ),
            ['GET', $https . '/typo3/module' . self::ACTIVE . '?id=1'],
            $module(self::ACTIVE . '/update', 'id=1', ['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'clear' => 'Clear'], 'wrong'),
            $module(self::EDITOR, 'id=1', ['_savedok' => '1', 'data' => ['oracle.text' => 'x'], 'check' => ['oracle.text' => 'checked']], 'wrong'),
            $module(self::INFO, 'id=3', ['action' => 'createExtensionTemplate'], 'wrong'),
            // the token of another route
            $module(self::ACTIVE . '/update', 'id=1', ['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'clear' => 'Clear'], '{token:/typo3/module' . self::ACTIVE . '}'),
            $module(self::ACTIVE . '/update', 'id=1&pageUid=1&type=setup&currentObjectPath=page.20&clear=1'),
            [
                'GET',
                $https . '/typo3/module' . self::ACTIVE . '?token={token:/typo3/module' . self::ACTIVE . '}&id=1',
                ['headers' => ['Referer' => $https . '/typo3/main', 'Sec-Fetch-Dest' => 'document']],
            ],
        ]];

        foreach (['editor', 'reader'] as $user) {
            yield $user => [[
                ...$start($user),
                ...array_map(
                    static fn(string $path): array => $module($path, 'id=2'),
                    [
                        '/web/ts', self::RECORDS, self::EDITOR, self::INFO, self::ACTIVE, self::ACTIVE . '/edit', self::ANALYZER,
                        self::ANALYZER . '/source', self::ANALYZER . '/sourceWithIncludes', '/pagetsconfig', '/pagetsconfig/records',
                        '/pagetsconfig/active', $includes, $includes . '/source', $includes . '/sourceWithIncludes',
                    ]
                ),
                $module(self::ACTIVE . '/update', '', ['pageUid' => '1', 'type' => 'setup', 'currentObjectPath' => 'page.20', 'clear' => 'Clear']),
                $module(self::EDITOR, 'id=1', ['_savedok' => '1', 'data' => ['oracle.text' => 'x'], 'check' => ['oracle.text' => 'checked']]),
                $module(self::INFO, 'id=3', ['action' => 'createNewWebsiteTemplate']),
                $home,
                // deleted pages, the second one never was visible to these users
                $module('/web/layout', 'id=6'),
                $module('/web/layout', 'id=9'),
                // outside of the page mounts
                $module('/web/layout', 'id=10'),
            ]];
        }
    }

    protected function setUp(): void
    {
        FunctionalTestCase::setUp();
        // the TypoScript cache of the scenario before does not notice changed "basedOn" records
        $this->get(CacheManager::class)->flushCaches();
        $this->importCSVDataSet(__DIR__ . '/TypoScriptFixtures/typoscript.csv');
        $language = $this->buildDefaultLanguageConfiguration('EN', '/');
        $this->writeSiteConfiguration('modules', $this->buildSiteConfiguration(1, 'https://localhost/'), [
            $language,
            $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
        ]);
        $this->writeSiteConfiguration('sets', [
            ...$this->buildSiteConfiguration(20, 'https://sets.localhost/'),
            'websiteTitle' => 'Sets & <b>titles</b>',
            'dependencies' => ['rust-oracle/tstemplate'],
        ], [$language]);
        $this->writeSiteConfiguration('nested', [
            ...$this->buildSiteConfiguration(22, 'https://nested.localhost/'),
            'dependencies' => ['rust-oracle/tstemplate'],
        ], [$language]);
        foreach (self::SITE_FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, $content);
        }
    }

    /**
     * The pages of the login are not compared, the recording is smaller without them.
     */
    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $file = __DIR__ . '/../tests/fixtures/' . self::FIXTURE;
        $recording = json_decode(file_get_contents($file));
        foreach ($recording->scenarios as $scenario) {
            foreach ($scenario->steps as $step) {
                if (!$step->request->compare) {
                    $step->response->body = '';
                }
            }
        }
        file_put_contents($file, json_encode($recording, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR) . "\n");
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        foreach (['sets', 'nested'] as $site) {
            $environment['sites'][$site] = file_get_contents($this->instancePath . '/typo3conf/sites/' . $site . '/config.yaml');
        }
        $environment['files'] = self::SITE_FILES;
        return $environment;
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = parent::observedTables();
        foreach (['sys_template' => 'uid', 'sys_history' => 'uid', 'sys_refindex' => 'hash'] as $table => $order) {
            $tables[$table] = $connection->executeQuery('SELECT * FROM ' . $table . ' ORDER BY ' . $order)->fetchAllAssociative();
        }
        return $tables;
    }
}
