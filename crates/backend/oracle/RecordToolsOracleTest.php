<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records small tools of the backend: the search in relation fields, sorting the subpages of a
 * page, and generated passwords.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/RecordToolsOracleTest.php
 */
final class RecordToolsOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'record-tools.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'filelist', 'info', 'belog', 'beuser', 'styleguide'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['sitename' => 'Rust tools'],
        'GFX' => ['processor_enabled' => false],
    ];

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $page = ['perms_userid' => 1, 'perms_groupid' => 1, 'perms_user' => 31, 'perms_group' => 27, 'doktype' => 1];
        foreach ([
            ['Banana', 'c', 'x', 30, 10, 27],
            ['apple <b>', 'a', '', 10, 30, 27],
            ['Cherry', 'b', 'y', 20, 20, 27],
            ['Date', 'b', 'y', 20, 20, 1],
            ['Elderberry', '', '', 5, 5, 0],
        ] as $index => [$title, $subtitle, $navigation, $changed, $created, $permissions]) {
            $connection->insert('pages', ['uid' => 40 + $index, 'pid' => 14, 'title' => $title, 'subtitle' => $subtitle, 'nav_title' => $navigation, 'tstamp' => 1700000000 + $changed, 'crdate' => 1700000000 + $created, 'sorting' => 256 * ($index + 1), 'perms_group' => $permissions] + $page);
        }
        $connection->insert('pages', ['uid' => 50, 'pid' => 14, 'title' => 'Banane', 'sys_language_uid' => 1, 'l10n_parent' => 40, 'sorting' => 256] + $page);
        // more than one query returns, and only the last ones on a page the editor may see
        for ($index = 0; $index < 120; $index++) {
            $connection->insert('tt_content', ['uid' => 1000 + $index, 'pid' => $index < 110 ? 44 : 14, 'CType' => 'text', 'header' => 'Many ' . sprintf('%03d', $index), 'sorting' => $index]);
        }
        foreach (['100% cotton', 'under_score', 'back\\slash', '"quoted"', 'Hidden', 'Deleted', str_repeat('Long title ', 10)] as $index => $header) {
            $connection->insert('tt_content', ['uid' => 300 + $index, 'pid' => 14, 'CType' => 'text', 'header' => $header, 'subheader' => 'Special', 'bodytext' => 'Special', 'hidden' => (int)($header === 'Hidden'), 'deleted' => (int)($header === 'Deleted'), 'sorting' => $index]);
        }
        foreach (['One', 'Two', 'Three'] as $index => $value) {
            $connection->insert('tx_styleguide_staticdata', ['uid' => $index + 1, 'pid' => 14, 'value_1' => 'Static ' . $value]);
        }
        $connection->insert('sys_template', ['uid' => 90, 'pid' => 14, 'title' => 'Zebra template']);
        $connection->insert('tx_styleguide_elements_group', ['uid' => 1, 'pid' => 14]);
    }

    protected function environment(): array
    {
        return ['uniqueIds' => true] + parent::environment();
    }

    protected function observedTables(): array
    {
        $tables = parent::observedTables();
        // the logger of PHP, which the Rust port does not have, also writes to this table
        $tables['sys_log'] = array_values(array_filter($tables['sys_log'], static fn(array $entry): bool => $entry['component'] === ''));
        $tables['pages'] = $this->get(ConnectionPool::class)->getConnectionForTable('pages')->executeQuery('SELECT uid, pid, sorting FROM pages ORDER BY uid')->fetchAllAssociative();
        $tables['tx_styleguide_elements_group'] = $this->get(ConnectionPool::class)->getConnectionForTable('pages')->executeQuery('SELECT uid, flex_1 FROM tx_styleguide_elements_group ORDER BY uid')->fetchAllAssociative();
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $headers = ['headers' => ['Referer' => $https . '/typo3/main']];
        $start = static fn(string $username): array => [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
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
        $get = static fn(string $route, string $query = '', array $options = []): array => ['GET', $https . '/typo3/' . $route . '?token={token:/typo3/' . $route . '}' . ($query !== '' ? '&' . $query : ''), $options + $headers];
        $post = static fn(string $route, array $body, array $options = []): array => ['POST', $https . '/typo3/' . $route . '?token={token:/typo3/' . $route . '}', $options + $headers + ['body' => $body]];

        $suggest = static fn(string $table, string $field, string $value, array $further = [], array $options = []): array => $post('ajax/wizard/suggest/search', $further + ['value' => $value, 'tableName' => $table, 'fieldName' => $field, 'uid' => '40', 'pid' => '14', 'recordTypeValue' => ['records' => 'shortcut', 'shortcut' => '4'][$field] ?? ''], $options);
        $tsConfig = static fn(string $tsConfig): array => ['sql' => ["UPDATE pages SET TSconfig = '" . str_replace("'", "''", $tsConfig) . "' WHERE uid = 14"]];
        $structure = json_encode(['type' => 'tca', 'tableName' => 'tx_styleguide_elements_group', 'fieldName' => 'flex_1', 'dataStructureKey' => 'default']);
        $flex = static fn(array $further, string $value = 'Static'): array => $suggest('tx_styleguide_elements_group', 'flex_1', $value, $further + ['uid' => '1', 'dataStructureIdentifier' => $structure, 'flexFormSheetName' => 'sDb']);
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' search in relations' => [[
                ...$start($user),
                $suggest('pages', 'shortcut', 'a'),
                $suggest('pages', 'shortcut', 'Banana'),
                $suggest('pages', 'shortcut', 'x', ['uid' => '41']),
                $suggest('pages', 'shortcut', '42'),
                $suggest('pages', 'content_from_pid', 'e'),
                $suggest('tt_content', 'records', 'Many'),
                $suggest('tt_content', 'records', 'Many 11 5'),
                $suggest('tt_content', 'records', '"Many 11"'),
                $suggest('tt_content', 'records', '100%'),
                $suggest('tt_content', 'records', 'r_s'),
                $suggest('tt_content', 'records', 'k\\s'),
                $suggest('tt_content', 'records', 'quoted'),
                $suggest('tt_content', 'records', 'Hidden'),
                $suggest('tt_content', 'records', 'Deleted'),
                $suggest('tt_content', 'records', 'Long', ['recordTypeValue' => '']),
                $suggest('tt_content', 'records', ''),
                $suggest('tt_content', 'records', 'nothing'),
                $suggest('tt_content', 'records', "'"),
                $suggest('be_users', 'usergroup', 'a'),
                $suggest('sys_category', 'parent', 'Category'),
                $suggest('sys_category', 'items', 'a'),
                $suggest('sys_category', 'items', 'Zebra'),
                $suggest('tt_content', 'header', 'a'),
                $suggest('tt_content', 'unknown', 'a'),
                $suggest('unknown', 'header', 'a'),
                $flex(['flexFormFieldName' => 'group_db_1']),
                $flex(['flexFormFieldName' => 'group_db_2']),
                $flex(['flexFormFieldName' => 'missing']),
                $flex(['flexFormFieldName' => 'group_db_1', 'flexFormContainerName' => 'missing', 'flexFormContainerFieldName' => 'missing']),
                $suggest('tt_content', 'records', 'Many', [], $tsConfig(<<<'TSCONFIG'
                    TCEFORM.suggest.default.maxItemsInResultList = 3
                    TCEFORM.suggest.tt_content.pidList = 14
                    TCEFORM.tt_content.records.suggest.default {
                        additionalSearchFields = subheader, header
                        orderBy = uid DESC
                        maxPathTitleLength = 4
                    }
                    TCEFORM.pages.shortcut {
                        PAGE_TSCONFIG_ID = 41
                        PAGE_TSCONFIG_IDLIST = 40, 42, x
                        suggest.default.addWhere = AND {#pages}.{#uid} IN (###PAGE_TSCONFIG_ID###, ###PAGE_TSCONFIG_IDLIST###, ###CURRENT_PID###)
                    }
                    TCEFORM.be_users.usergroup {
                        PAGE_TSCONFIG_STR = it's
                        suggest.default.addWhere = AND {#title} != '###PAGE_TSCONFIG_STR###'
                    }
                    TCEFORM.pages.content_from_pid.suggest {
                        default.searchWholePhrase = 0
                        pages.pidList = 1
                        pages.pidDepth = 2
                        pages.searchCondition = AND doktype = 1
                    }
                    TSCONFIG)),
                $suggest('tt_content', 'records', 'Special'),
                $suggest('pages', 'shortcut', 'a'),
                $suggest('pages', 'content_from_pid', 'e'),
                $suggest('pages', 'content_from_pid', 'a'),
                $suggest('be_users', 'usergroup', 'e'),
                $suggest('pages', 'shortcut', 'a', [], $tsConfig("TCEFORM.pages.shortcut.PAGE_TSCONFIG_STR = text")),
            ]];
        }

        yield 'editor with other mount points' => [[
            ...$start('editor'),
            $suggest('pages', 'content_from_pid', 'e'),
        ], ['editor' => 'options.pageTree.altElementBrowserMountPoints = 14']];

        $control = static fn(string $route, array $parameters, array $further = [], array $options = []): array => $get('wizard/' . $route, http_build_query(['P' => $parameters] + $further), $options);
        $addToFlex = static fn(string $setValue, int $uid, string $path = 'data/sDb/lDEF/group_db_2/vDEF'): array => $control('add', ['params' => ['table' => 'tx_styleguide_staticdata', 'pid' => '14', 'setValue' => $setValue], 'table' => 'tx_styleguide_elements_group', 'field' => 'flex_1', 'uid' => '1', 'flexFormPath' => $path, 'returnUrl' => '/typo3/record/edit?a=b'], ['returnEditConf' => '{"tx_styleguide_staticdata":{"' . $uid . '":"edit"}}']);
        $editFlex = static fn(string $path, array $further = []): array => $control('edit', ['table' => 'tx_styleguide_elements_group', 'field' => 'flex_1', 'flexFormDataStructureIdentifier' => $structure, 'flexFormDataStructurePath' => $path, 'currentSelectedValues' => 'tx_styleguide_staticdata_1,tx_styleguide_staticdata_3'] + $further);
        $marker = static fn(string $route, string $marker, array $further = [], array $options = []): array => $control($route, ['params' => ['table' => 'tt_content', 'pid' => $marker, 'setValue' => 'append']] + $further + ['table' => 'tt_content', 'field' => 'records', 'uid' => '300', 'returnUrl' => '/typo3/record/edit?a=b'], [], $options);
        $markerTsConfig = $tsConfig("TCEFORM.tt_content.records {\n PAGE_TSCONFIG_ID = 41\n PAGE_TSCONFIG_STR = text\n types.text.PAGE_TSCONFIG_ID = 42\n}\nTCEFORM.pages.content_from_pid.PAGE_TSCONFIG_ID = 43");
        yield 'field controls' => [[
            ...$start('admin'),
            // the tokens of the routes of the controls
            $get('record/edit', 'edit%5Btx_styleguide_elements_group%5D%5B1%5D=edit'),
            $addToFlex('append', 1),
            $addToFlex('append', 2),
            $addToFlex('prepend', 3),
            $addToFlex('', 1),
            $addToFlex('set', 2),
            $addToFlex('other', 1),
            $addToFlex('append', 2),
            $addToFlex('append', 2, 'data/sDb/lDEF/missing/vDEF'),
            $editFlex('sheets/sDb/ROOT/el/group_db_2/config'),
            $editFlex('sheets/sDb/ROOT/el/missing/config'),
            $editFlex('sheets/sDb/ROOT/sheetTitle'),
            $editFlex(''),
            $marker('add', '###PAGE_TSCONFIG_ID###', [], $markerTsConfig),
            $marker('add', '###PAGE_TSCONFIG_ID###', ['uid' => '1000']),
            $marker('add', '###PAGE_TSCONFIG_ID###', ['uid' => 'NEW1']),
            $marker('add', '###PAGE_TSCONFIG_ID###', ['table' => 'pages', 'field' => 'content_from_pid', 'uid' => '14']),
            $marker('add', '###PAGE_TSCONFIG_STR###'),
            $marker('add', '###PAGE_TSCONFIG_IDLIST###'),
            $marker('add', '###CURRENT_PID###'),
            $marker('add', '###THIS_UID###'),
            $marker('add', '###SITEROOT###'),
            $marker('add', '###'),
            $marker('list', '###PAGE_TSCONFIG_ID###'),
            $marker('list', '###PAGE_TSCONFIG_ID###', ['uid' => 'NEW1', 'pid' => '14']),
            $marker('list', '###PAGE_TSCONFIG_ID###', ['uid' => 'NEW1', 'pid' => '-300']),
            $marker('list', '###PAGE_TSCONFIG_ID###', ['uid' => 'NEW1', 'pid' => '-999']),
            $marker('list', '###PAGE_TSCONFIG_ID###', ['uid' => 'NEW1', 'pid' => 'text']),
            $marker('list', '###CURRENT_PID###', ['uid' => 'NEW1', 'pid' => '-300']),
            $marker('list', '###CURRENT_PID###', ['uid' => 'NEW1', 'pid' => '-999']),
            $marker('list', '###CURRENT_PID###', ['uid' => 'NEW1', 'pid' => 'text']),
        ]];

        $sort = static fn(string $query, array $options = []): array => $get('pages/sort', $query, $options);
        $contextMenu = $get('ajax/context-menu', 'table=pages&uid=14');
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' sorting pages' => [[
                ...$start($user),
                $contextMenu,
                $sort('id=14'),
                $sort('id=14&newSortBy=title'),
                $sort('id=14&newSortBy=reverseCurrentSorting'),
                $sort('id=14&newSortBy=subtitle'),
                $sort('id=14&newSortBy=nav_title'),
                $sort('id=14&newSortBy=tstamp'),
                $sort('id=14&newSortBy=crdate'),
                $sort('id=14&newSortBy=uid'),
                $sort('id=40'),
                $sort('id=0'),
                $sort('id=999'),
                $sort('id=9&newSortBy=title'),
                $sort('id=14&newSortBy=title', ['sql' => ['UPDATE pages SET perms_group = 0 WHERE uid = 14']]),
            ]];
        }

        $qrCode = static fn(array $parameters): array => $get('ajax/qrcode/generate', http_build_query($parameters));
        $qrDownload = static fn(array $body): array => $post('ajax/qrcode/download', $body);
        $address = 'https://localhost/two-columns?a=b&c[]=d#x';
        yield 'QR codes' => [[
            ...$start('editor'),
            $qrCode(['content' => $address]),
            ...array_map(static fn(string $size): array => $qrCode(['content' => $address, 'size' => $size]), ['small', 'medium', 'large', 'mega', 'other']),
            $qrCode(['content' => '0123456789']),
            $qrCode(['content' => 'HTTPS://LOCALHOST/A-B*C:D']),
            $qrCode(['content' => 'grün']),
            $qrCode(['content' => '日本']),
            $qrCode(['content' => str_repeat('a', 1200)]),
            $qrCode(['content' => str_repeat('a', 3000)]),
            $qrCode(['content' => '']),
            $qrCode([]),
            $qrDownload(['content' => $address]),
            $qrDownload(['content' => $address, 'size' => 'mega', 'format' => 'svg']),
            // stays an SVG without an image library
            $qrDownload(['content' => $address, 'size' => 'large', 'format' => 'png']),
            $qrDownload(['content' => $address, 'format' => 'gif']),
            $qrDownload(['content' => '']),
        ]];

        $password = static fn(array $body): array => $post('ajax/password/generate', $body);
        yield 'passwords and an empty page' => [[
            ...$start('editor'),
            $password([]),
            $password(['passwordPolicy' => 'default']),
            $password(['passwordPolicy' => 'secretToken']),
            $password(['passwordPolicy' => 'null', 'passwordRules' => ['length' => '20', 'specialCharacters' => '1']]),
            $password(['passwordPolicy' => 'unknown']),
            $password(['passwordPolicy' => '']),
            $password(['passwordRules' => 'text']),
            $password(['passwordRules' => ['length' => '7']]),
            $password(['passwordRules' => ['random' => 'hex']]),
            $password(['passwordRules' => ['random' => 'other']]),
            $password(['passwordRules' => ['lowerCaseCharacters' => 'no', 'upperCaseCharacters' => 'false', 'digitCharacters' => '0']]),
            // without modules, forms lead back to the empty page
            $get('record/edit', 'edit%5Bpages%5D%5B14%5D=edit&columnsOnly%5Bpages%5D%5B0%5D=title', ['sql' => ["UPDATE be_groups SET groupMods = ''"]]),
            $get('empty'),
        ]];
    }
}
