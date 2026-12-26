<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records the download of records in the List module as CSV and JSON.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/RecordDownloadOracleTest.php
 */
final class RecordDownloadOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'record-download.json';

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('tt_content');
        foreach ([
            '=1+1',
            "\t\n=5",
            '@"quoted" \\"text\\"',
            'semi;colon, comma | pipe \'single\'',
            '-17',
            '1.5',
            '0',
            '',
            '--',
            "two\r\nlines",
            'Umlaut äöü €',
        ] as $index => $header) {
            $connection->insert('tt_content', [
                'uid' => 200 + $index,
                'pid' => 14,
                'sorting' => $index + 1,
                'CType' => 'text',
                'header' => $header,
                'bodytext' => '<p>' . $header . '</p>',
                'rowDescription' => $header,
                'tstamp' => 1700000000 + $index,
                'crdate' => 1700000000,
                'starttime' => $index * 86400,
            ]);
        }
        foreach ([1, 2] as $language) {
            $connection->insert('tt_content', ['uid' => 220 + $language, 'pid' => 14, 'sorting' => 1, 'CType' => 'text', 'header' => 'Translation ' . $language, 'sys_language_uid' => $language, 'l18n_parent' => 200]);
        }
        $connection->insert('tt_content', ['uid' => 230, 'pid' => 14, 'sorting' => 20, 'CType' => 'text', 'header' => 'All languages', 'sys_language_uid' => -1]);
    }

    protected function observedTables(): array
    {
        $tables = parent::observedTables();
        // the logger of PHP, which the Rust port does not have, also writes to this table
        $tables['sys_log'] = array_values(array_filter($tables['sys_log'], static fn(array $entry): bool => $entry['component'] === ''));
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
            // the tokens of the routes of the list
            ['GET', $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&id=14', $headers + ['compare' => false]],
        ];
        $settings = static fn(string $query, array $sql = []): array => [
            'GET',
            $https . '/typo3/ajax/record/download/settings?token={token:/typo3/ajax/record/download/settings}' . $query,
            $headers + ($sql !== [] ? ['sql' => $sql] : []),
        ];
        $download = static fn(array $body, array $sql = []): array => [
            'POST',
            $https . '/typo3/record/download?token={token:/typo3/record/download}',
            $headers + ['body' => $body] + ($sql !== [] ? ['sql' => $sql] : []),
        ];
        $content = ['table' => 'tt_content', 'id' => '14', 'searchString' => '', 'searchLevels' => '0', 'sortField' => '', 'sortRev' => '0'];
        $csv = $content + ['format' => 'csv', 'csv' => ['delimiter' => ',', 'quote' => '"']];
        $json = static fn(string $meta, array $further = []): array => $further + $content + ['format' => 'json', 'json' => ['meta' => $meta]];
        // PostgreSQL folds a name without quotes to lower case, MySQL reads double quotes as a text
        $column = getenv('typo3DatabaseDriver') === 'pdo_pgsql' ? '"TSconfig"' : 'TSconfig';
        $tsConfig = static fn(string $tsConfig): array => ['UPDATE pages SET ' . $column . " = '" . str_replace("'", "''", $tsConfig) . "' WHERE uid = 14"];
        foreach (['admin', 'editor'] as $user) {
            yield $user => [[
                ...$start($user),
                $settings('&id=14&table=tt_content&searchString=%22%3Cb%3E&searchLevels=1&sortField=header&sortRev=1'),
                $settings('&id=14'),
                $settings('&table=unknown'),
                $download($csv),
                $download(['allColumns' => '1'] + $csv),
                $download(['allColumns' => '1', 'rawValues' => '1'] + $csv),
                $download(['sortField' => 'header', 'sortRev' => '1', 'csv' => ['delimiter' => ';', 'quote' => "'"]] + $csv),
                $download(['searchString' => 'line'] + $csv),
                $download(['csv' => ['delimiter' => '||', 'quote' => '"']] + $csv),
                $download(['csv' => ['delimiter' => ',', 'quote' => '']] + $csv),
                $download($content + ['format' => 'csv']),
                $download($json('prefix')),
                $download($json('none', ['allColumns' => '1'])),
                $download($json('none', ['allColumns' => '1', 'rawValues' => '1'])),
                $download($json('full', ['searchString' => 'Umlaut', 'searchLevels' => '1'])),
                $download($json('full', ['rawValues' => '1', 'rawvalues' => '1'])),
                $download($json('unknown')),
                $download(['filename' => 'own'] + $csv),
                $download(['filename' => 'own.csv'] + $csv),
                $download(['filename' => 'own...'] + $csv),
                $download(['filename' => 'own.json'] + $csv),
                $download(['filename' => 'own.csv"; x="'] + $csv),
                $download(['filename' => 'own"; x=".csv'] + $csv),
                $download(['filename' => "own\n"] + $csv),
                $download(['format' => 'xml'] + $csv),
                $download(['format' => ''] + $csv),
                $download(['table' => ''] + $csv),
                $download(['table' => 'unknown'] + $csv),
                $download(['table' => 'be_users', 'id' => '0', 'allColumns' => '1'] + $csv),
                $download(['table' => 'pages', 'id' => '1', 'allColumns' => '1'] + $csv),
                $download(['table' => 'sys_category', 'id' => '6'] + $csv),
                $download(['table' => 'tt_content', 'id' => '0'] + $csv),
                $download(['table' => 'tt_content', 'id' => '0', 'searchString' => 'Umlaut'] + $csv),
                $download(['table' => 'tt_content', 'id' => '0', 'searchString' => 'Umlaut', 'searchLevels' => '4'] + $csv),
                $download(['table' => 'tt_content', 'id' => '999'] + $csv),
                $download($csv, ['UPDATE pages SET perms_userid = 1, perms_user = 31, perms_group = 0, perms_everybody = 0 WHERE uid = 14']),
                $download($csv, ['UPDATE pages SET perms_group = 27 WHERE uid = 14', "UPDATE be_groups SET tables_select = 'pages', tables_modify = 'pages'"]),
            ]];
        }
        yield 'page TSconfig' => [[
            ...$start('admin'),
            $settings('&id=14&table=tt_content', $tsConfig(<<<'TSCONFIG'
                mod.web_list {
                    csvDelimiter = ;
                    csvQuote = #
                    searchLevel.default = 1
                    downloadPresets.tt_content {
                        10.label = LLL:EXT:core/Resources/Private/Language/locallang_general.xlf:LGL.header
                        10.columns = bodytext, header
                        10.identifier = own
                        20.label = Hash <b>
                        20.columns = uid,unknown,CType
                        30.label = Without columns
                        40.columns = uid
                        50.label = Nothing allowed
                        50.columns = unknown
                        50.identifier = none
                        60 = text
                        70.label = Replaced
                        70.columns = uid,header
                        70.identifier = own
                    }
                }
                TCEFORM.tt_content {
                    header.label = Own label :
                    CType.label.default = Kind
                }
                TSCONFIG)),
            $settings('&id=14&table=pages'),
            $download($content + ['format' => 'csv']),
            $download(['preset' => 'own'] + $csv),
            $download(['preset' => md5('Hash <b>uidunknownCType')] + $csv),
            $download(['preset' => 'none'] + $csv),
            $download(['preset' => 'missing'] + $csv),
            $download(['preset' => 'own', 'rawValues' => '1'] + $json('full')),
            $download($csv, $tsConfig("mod.web_list.hideTranslations = pages,tt_content\nmod.web_list.csvDelimiter = |\nmod.web_list.csvQuote = '")),
            $settings('&id=14&table=tt_content'),
            $download($csv, $tsConfig('mod.web_list.hideTranslations = *')),
        ]];
    }
}
