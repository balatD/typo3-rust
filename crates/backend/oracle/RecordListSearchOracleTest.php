<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records the search of the List module with words of digits, through the download of the
 * found records: a number is compared with the uid and with number and date fields, and looked
 * for in the texts; on PostgreSQL that needs casts.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/RecordListSearchOracleTest.php
 */
final class RecordListSearchOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'record-list-search.json';

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('tt_content');
        foreach ([
            201 => ['header' => 'found by its uid'],
            205 => ['header' => 'the number 201 in a text'],
            206 => ['header' => 'a width', 'imagewidth' => 201],
            207 => ['header' => 'a start', 'starttime' => 201],
            208 => ['header' => 'in the body', 'bodytext' => '<p>12015</p>'],
            209 => ['header' => 'Percent 100% and under_score and \'quote\''],
            210 => ['header' => 'nothing of it'],
        ] as $uid => $fields) {
            $connection->insert('tt_content', $fields + [
                'uid' => $uid,
                'pid' => 14,
                'sorting' => $uid,
                'CType' => 'text',
                'tstamp' => 1700000000,
                'crdate' => 1700000000,
            ]);
        }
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
            // its form has the token of the download
            ['GET', $https . '/typo3/ajax/record/download/settings?token={token:/typo3/ajax/record/download/settings}&id=14&table=tt_content', $headers + ['compare' => false]],
        ];
        $search = static fn(string $word, array $further = []): array => [
            'POST',
            $https . '/typo3/record/download?token={token:/typo3/record/download}',
            $headers + ['body' => $further + [
                'table' => 'tt_content',
                'id' => '14',
                'searchString' => $word,
                'searchLevels' => '0',
                'sortField' => 'uid',
                'sortRev' => '0',
                'format' => 'csv',
                'csv' => ['delimiter' => ',', 'quote' => '"'],
            ]],
        ];
        foreach (['admin', 'editor'] as $user) {
            yield $user => [[
                ...$start($user),
                $search('201'),
                $search('201', ['id' => '0', 'searchLevels' => '4']),
                $search('99999999'),
                $search('0'),
                $search('-17'),
                $search('100%'),
                $search('under_score'),
                $search('\'quote\''),
                $search('2015'),
                // a table with a JSON field, which PostgreSQL does not compare with a text
                $search('1', ['table' => 'be_users', 'id' => '0']),
                $search('99999999', ['table' => 'be_users', 'id' => '0']),
            ]];
        }
    }
}
