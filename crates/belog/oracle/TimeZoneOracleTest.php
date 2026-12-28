<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Belog;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\RustOracle\Backend\BackendModulesOracleTest;

require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';
require_once __DIR__ . '/../../backend/oracle/Clock.php';

/**
 * Records the backend with `SYS.phpTimeZone` of zones that change their clocks, one of them west of UTC, at
 * times around both changes: forms, saved dates, lists, the history, the log and downloads.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/belog/oracle/TimeZoneOracleTest.php
 */
final class TimeZoneOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = '../../../belog/tests/fixtures/time-zones.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'info', 'belog', 'beuser', 'filelist'];

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_dates'];

    /**
     * Zone => the last second before the clock changes in spring and autumn 2035: in the past the cookies
     * of the login have expired.
     */
    private const ZONES = [
        'Europe/Berlin' => [2058397199, 2077145999],
        'America/New_York' => [2057209199, 2077768799],
    ];

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        // Dates on both sides of the changes, and long ago
        $uid = 0;
        foreach (self::ZONES as $changes) {
            foreach ($changes as $change) {
                foreach ([-90000, -1800, 1, 5400, 86400] as $offset) {
                    $time = $change + $offset;
                    $day = 86400 * intdiv($time, 86400);
                    $connection->insert('tx_rustoracle_dates', [
                        'uid' => ++$uid, 'pid' => 1, 'title' => 'Date ' . $uid, 'crdate' => $time, 'tstamp' => $time,
                        'moment' => $time, 'second' => $time, 'day' => $day, 'ageless' => $time, 'clock' => $time % 86400, 'watch' => $time % 86400, 'limited' => $time, 'shown' => $time,
                        'starttime' => $uid % 5 === 0 ? $time : 0, 'endtime' => $uid % 5 === 1 ? $time + 31536000 : 0,
                    ]);
                    $connection->insert('sys_log', ['userid' => 1, 'type' => 1, 'action' => 2, 'tstamp' => $time, 'details' => 'Entry ' . $uid, 'log_data' => 'a:0:{}', 'tablename' => 'tx_rustoracle_dates', 'recuid' => $uid, 'IP' => '127.0.0.1', 'workspace' => 0, 'event_pid' => 1, 'channel' => 'content', 'level' => 'info']);
                    $connection->insert('sys_history', ['tstamp' => $time, 'actiontype' => 2, 'usertype' => 'BE', 'userid' => 1, 'recuid' => 1, 'tablename' => 'tx_rustoracle_dates', 'history_data' => json_encode(['oldRecord' => ['title' => 'Before ' . $uid, 'moment' => $time - 7200, 'day' => $day], 'newRecord' => ['title' => 'After ' . $uid, 'moment' => $time, 'day' => $day + 86400]]), 'workspace' => 0, 'correlation_id' => '']);
                }
            }
        }
        if ($connection->getDatabasePlatform() instanceof \Doctrine\DBAL\Platforms\PostgreSQLPlatform) {
            foreach (['tx_rustoracle_dates', 'sys_log', 'sys_history'] as $table) {
                $connection->executeStatement("SELECT setval(pg_get_serial_sequence('" . $table . "', 'uid'), (SELECT MAX(uid) FROM " . $table . '))');
            }
        }
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['uniqueIds'] = true;
        return $environment;
    }

    protected function observedTables(): array
    {
        $tables = parent::observedTables();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $tables['tx_rustoracle_dates'] = $connection->executeQuery('SELECT uid, tstamp, title, moment, second, day, ageless, clock, watch, limited, shown, starttime, endtime, native_moment, native_day, native_clock FROM tx_rustoracle_dates ORDER BY uid')->fetchAllAssociative();
        return $tables;
    }

    /**
     * Without the login every answer is the same redirect.
     */
    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $tsConfig = [], array $configuration = []): void
    {
        parent::record($steps, $tsConfig, $configuration);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        self::assertSame(21, (int)$connection->executeQuery('SELECT COUNT(*) FROM tx_rustoracle_dates')->fetchOne(), 'A record was created');
        self::assertGreaterThan(5, (int)$connection->executeQuery('SELECT COUNT(*) FROM tx_rustoracle_dates WHERE native_day IS NOT NULL')->fetchOne(), 'Records were saved');
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        foreach (self::ZONES as $zone => $changes) {
            foreach (['spring', 'autumn'] as $index => $season) {
                foreach (['before' => -5400, 'after' => 5400] as $name => $offset) {
                    $at = ['at' => $changes[$index] + $offset];
                    $day = (new \DateTimeImmutable('@' . $changes[$index]))->setTimezone(new \DateTimeZone($zone))->format('Y-m-d');
                    $get = static fn(string $route, string $query = ''): array => [
                        'GET', $https . '/typo3/' . $route . '?token={token:/typo3/' . $route . '}' . ($query !== '' ? '&' . $query : ''), ['headers' => ['Referer' => $https . '/typo3/main']] + $at,
                    ];
                    $edit = static fn(int $uid, string $command = 'edit'): array => $get('record/edit', 'edit%5Btx_rustoracle_dates%5D%5B' . $uid . '%5D=' . $command);
                    $save = static fn(int|string $uid, array $fields): array => [
                        'POST', $https . '/typo3/record/commit?token={token:/typo3/record/commit}',
                        ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => ['data' => ['tx_rustoracle_dates' => [$uid => $fields]], 'redirect' => '/typo3/main']] + $at,
                    ];
                    $times = static fn(string $time): array => array_fill_keys(['moment', 'second', 'day', 'ageless', 'clock', 'watch', 'limited', 'starttime', 'native_moment', 'native_day', 'native_clock'], $day . 'T' . $time);
                    $log = static fn(array $constraint): array => [
                        'POST', $https . '/typo3/module/system/log?token={token:/typo3/module/system/log}',
                        ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => ['constraint' => $constraint + ['userOrGroup' => '0', 'number' => '50', 'workspaceUid' => '-99', 'manualDateStart' => '', 'manualDateStop' => '', 'channel' => '', 'level' => 'debug']]] + $at,
                    ];
                    yield $zone . ' ' . $name . ' the change in ' . $season => [[
                        ['GET', $https . '/typo3/login', ['compare' => false] + $at],
                        ['POST', $https . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                            'login_status' => 'login', 'username' => 'admin', 'p_field' => '', 'userident' => self::PASSWORD, 'loginRefresh' => '', '__RequestToken' => '{requestToken}', 'commandLI' => '',
                        ]] + $at],
                        ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login']] + $at],
                        ...array_map($edit, $index === 0 ? [1, 2, 3, 11, 12, 13] : [6, 7, 8, 16, 17, 18]),
                        $edit(1, 'new'),
                        $get('module/content/records', 'id=1&table=tx_rustoracle_dates'),
                        $get('record/info', 'table=pages&uid=1'),
                        $get('record/history', 'element=tx_rustoracle_dates:1'),
                        // Saved by the clock: before, in and after the hour that is missing or comes twice
                        $save(1, $times('00:30:00')),
                        $save(2, $times('01:30:15')),
                        $save(3, $times('02:30:15')),
                        $save(4, $times('03:30:00')),
                        $save(5, $times('02:30:00Z')),
                        $save(6, $times('23:59:59+05:30')),
                        $save('NEW1', ['pid' => 1, 'title' => 'New'] + $times('12:00:00')),
                        $edit(2),
                        $edit(3),
                        $save(7, array_fill_keys(['moment', 'day', 'clock', 'watch', 'starttime', 'native_moment', 'native_day', 'native_clock'], (string)($changes[$index] + 3601))),
                        $get('module/system/log'),
                        $log(['manualDateStart' => $day . 'T01:30:00', 'manualDateStop' => $day . 'T23:00:00']),
                        $log([]),
                    ], [], ['SYS' => ['phpTimeZone' => $zone]]];
                }
            }
        }
    }
}
