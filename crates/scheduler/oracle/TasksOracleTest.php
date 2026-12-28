<?php

/*
 * Records the tasks of the scheduler itself: what they change, and what stays as it is.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/scheduler/oracle/TasksOracleTest.php
 */

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Scheduler;

use Doctrine\DBAL\Platforms\PostgreSQLPlatform;
use TYPO3\CMS\Core\Cache\Backend\NullBackend;
use TYPO3\CMS\Core\Cache\Backend\SimpleFileBackend;
use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\RustOracle\Backend\BackendModulesOracleTest;
use TYPO3\CMS\RustOracle\Schema\StoredSchema;
use TYPO3\CMS\Scheduler\Task\CachingFrameworkGarbageCollectionTask;
use TYPO3\CMS\Scheduler\Task\FileStorageExtractionTask;
use TYPO3\CMS\Scheduler\Task\FileStorageIndexingTask;
use TYPO3\CMS\Scheduler\Task\IpAnonymizationTask;
use TYPO3\CMS\Scheduler\Task\OptimizeDatabaseTableTask;
use TYPO3\CMS\Scheduler\Task\RecyclerGarbageCollectionTask;
use TYPO3\CMS\Scheduler\Task\TableGarbageCollectionTask;

require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';
require_once __DIR__ . '/../../backend/oracle/Clock.php';
require_once __DIR__ . '/Clock.php';

final class TasksOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = '../../../scheduler/tests/fixtures/tasks.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'scheduler'];

    protected array $testExtensionsToLoad = ['typo3/sysext/scheduler/Tests/Functional/Task/Fixtures/Extensions/test_table_garbage_collection'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Tasks',
            'caching' => ['cacheConfigurations' => [
                'oracle' => ['backend' => Typo3DatabaseBackend::class],
                'oracle_default' => ['groups' => ['all']],
                'oracle_files' => ['backend' => SimpleFileBackend::class],
                'oracle_null' => ['backend' => NullBackend::class],
            ]],
        ],
    ];

    /** In 2035: the files of a test, which are created now, are old then. */
    private const NOW = 2058399000;

    private const DAY = 86400;

    private const OLD = self::NOW - 31 * self::DAY;

    private const YOUNG = self::NOW - 29 * self::DAY;

    /** The files with the time of their last change. */
    private const TREE = [
        'fileadmin/_recycler_/old.txt' => self::OLD,
        'fileadmin/_recycler_/young.txt' => self::YOUNG,
        'fileadmin/_recycler_/exact.txt' => self::NOW - 30 * self::DAY,
        'fileadmin/_recycler_/emptied/old.txt' => self::OLD,
        'fileadmin/_recycler_/hidden/.old' => self::OLD,
        'fileadmin/_recycler_/.old' => self::OLD,
        'fileadmin/_recycler_/_recycler_/old.txt' => self::OLD,
        'fileadmin/folder/_recycler_/old.txt' => self::OLD,
        'fileadmin/folder/_recycler_/young.txt' => self::YOUNG,
        'fileadmin/folder/_recycler_/kept/young.txt' => self::YOUNG,
        'fileadmin/folder/_recycler_/kept/deep/old.txt' => self::OLD,
        'fileadmin/folder/old.txt' => self::OLD,
        'fileadmin/folder/recycler/old.txt' => self::OLD,
        'fileadmin/_processed_/old.txt' => self::OLD,
        'fileadmin/_processed_/_recycler_/old.txt' => self::OLD,
        'fileadmin/_recycler_old/old.txt' => self::OLD,
        'documents/_recycler_/old.txt' => self::OLD,
        'documents/old.txt' => self::OLD,
        'documents/denied/_recycler_/denied.php' => self::OLD,
        'documents/denied/_recycler_/old.txt' => self::OLD,
        'hidden/_recycler_/old.txt' => self::OLD,
        'hidden/old.txt' => self::OLD,
        'outside/_recycler_/old.txt' => self::OLD,
        'outside/old.txt' => self::OLD,
        'outside/young.txt' => self::YOUNG,
        'elsewhere/_recycler_/old.txt' => self::OLD,
        'elsewhere/old.txt' => self::OLD,
        'indexed/sub/new.txt' => self::OLD,
        'indexed/changed.txt' => self::OLD,
        'indexed/same.txt' => self::OLD,
        'indexed/moved-to.txt' => self::OLD,
        'indexed/.hidden.txt' => self::OLD,
        'indexed/_processed_/image.txt' => self::OLD,
    ];

    private const ROOTS = ['fileadmin', 'documents', 'hidden', 'outside', 'elsewhere', 'indexed'];

    /** Links out of the storage and to a file in it. */
    private const LINKS = [
        'fileadmin/_recycler_/link-to-folder' => '../../outside',
        'fileadmin/_recycler_/link-to-file.txt' => '../folder/old.txt',
        'fileadmin/link-to-recycler' => '../elsewhere',
    ];

    protected function setUp(): void
    {
        parent::setUp();
        foreach (self::ROOTS as $root) {
            exec('rm -rf ' . escapeshellarg($this->instancePath . '/' . $root));
        }
        foreach (self::TREE as $file => $time) {
            $path = $this->instancePath . '/' . $file;
            GeneralUtility::mkdir_deep(dirname($path));
            file_put_contents($path, $file);
            touch($path, $time);
        }
        foreach (self::LINKS as $link => $target) {
            symlink($target, $this->instancePath . '/' . $link);
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('tx_scheduler_task');
        $connection->executeStatement('DELETE FROM sys_file_storage');
        foreach ([[1, 'fileadmin', 1, 1], [2, 'documents', 1, 1], [3, 'hidden', 0, 1], [4, 'indexed', 1, 1]] as [$uid, $folder, $browsable, $online]) {
            $connection->insert('sys_file_storage', [
                'uid' => $uid, 'pid' => 0, 'name' => $folder, 'driver' => 'Local', 'is_browsable' => $browsable, 'is_default' => $uid === 1 ? 1 : 0, 'is_public' => 1, 'is_writable' => 1, 'is_online' => $online, 'processingfolder' => '',
                'configuration' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><field index="basePath"><value index="vDEF">' . $folder . '/</value></field><field index="pathType"><value index="vDEF">relative</value></field><field index="caseSensitive"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>',
            ]);
        }
        $file = static fn(int $uid, string $name, int $time, array $more = []): array => $more + [
            'uid' => $uid, 'pid' => 0, 'storage' => 4, 'type' => 1, 'identifier' => '/' . $name, 'identifier_hash' => sha1('/' . $name), 'folder_hash' => sha1('/'), 'extension' => 'txt', 'mime_type' => 'text/plain', 'name' => $name,
            'sha1' => sha1('indexed/' . $name), 'size' => 5, 'modification_date' => $time, 'creation_date' => 1, 'tstamp' => 1, 'last_indexed' => 1, 'missing' => 0,
        ];
        foreach ([
            $file(1, 'changed.txt', self::OLD - 5), $file(2, 'same.txt', self::OLD), $file(3, 'gone.txt', self::OLD),
            $file(4, 'moved-from.txt', self::OLD, ['sha1' => sha1('indexed/moved-to.txt')]), $file(5, 'other.txt', self::OLD, ['storage' => 2]),
        ] as $row) {
            $connection->insert('sys_file', $row);
            $connection->insert('sys_file_metadata', ['uid' => $row['uid'], 'pid' => 0, 'file' => $row['uid'], 'title' => 'Title ' . $row['uid'], 'tstamp' => 1, 'crdate' => 1]);
        }

        // Around the limits of 180 and 30 days, in the future and without a time
        $ages = [0, 29, 30, 31, 179, 180, 181, 365];
        foreach ($ages as $index => $days) {
            foreach ([-1, 0, 1] as $step => $seconds) {
                $uid = 1 + 3 * $index + $step;
                $time = self::NOW - $days * self::DAY + $seconds;
                $connection->insert('sys_log', ['uid' => $uid, 'tstamp' => $time, 'details' => $days . ' days', 'IP' => ['198.51.100.7', '2001:db8:1:2:3:4:5:6', 'localhost'][$step]]);
                $connection->insert('sys_history', ['uid' => $uid, 'tstamp' => $time, 'tablename' => 'pages', 'recuid' => $uid]);
                $connection->insert('sys_http_report', ['uuid' => sprintf('11111111-1111-1111-1111-%012d', $uid), 'status' => 0, 'created' => $time, 'changed' => $time, 'type' => 'csp-report', 'scope' => 'frontend', 'request_time' => $time, 'summary' => 'Report ' . $uid]);
                $connection->insert('tx_testtablegarbagecollection_composite', ['identifier' => 'id-' . sprintf('%02d', $uid), 'scope' => 'test', 'tstamp' => $time]);
            }
        }
        foreach (['', '198.51.0.0', '198.51.100.0', '198.51.100.7', '2001:db8:1::', '2001:db8:1:2::', '::1', '::ffff:198.51.100.7', '1.2.3', '10.0.0.10'] as $index => $ip) {
            $connection->insert('sys_log', ['uid' => 100 + $index, 'tstamp' => 5, 'details' => 'Address', 'IP' => $ip]);
        }
        $connection->insert('sys_log', ['uid' => 200, 'tstamp' => 0, 'details' => 'Without a time', 'IP' => '198.51.100.7']);
        $connection->insert('sys_log', ['uid' => 201, 'tstamp' => self::NOW + self::DAY, 'details' => 'Tomorrow', 'IP' => '198.51.100.7']);
        foreach ([0, self::NOW - 1, self::NOW, self::NOW + 1] as $index => $time) {
            $connection->insert('tx_testtablegarbagecollection_expire', ['uid' => $index + 1, 'expire_field' => $time]);
        }

        $garbage = static fn(string $table, int $days = 0): array => [TableGarbageCollectionTask::class, ['selected_tables' => $table, 'number_of_days' => $days]];
        $anonymize = static fn(int $days, int $mask, string $table = 'sys_log'): array => [IpAnonymizationTask::class, ['selected_tables' => $table, 'number_of_days' => $days, 'parameters' => ['ip_mask' => $mask]]];
        $caches = static fn(string ...$backends): array => [CachingFrameworkGarbageCollectionTask::class, ['parameters' => ['cache_backends' => implode(',', $backends)]]];
        foreach ([
            1 => $garbage('sys_log'),
            2 => $garbage('sys_log', 30),
            3 => $garbage('sys_log', 365),
            4 => $garbage('sys_history'),
            5 => $garbage('sys_http_report'),
            6 => $garbage('tx_testtablegarbagecollection_expire', 100),
            7 => $garbage('tx_testtablegarbagecollection_composite', 180),
            8 => $garbage('pages'),
            9 => $garbage(''),
            10 => [TableGarbageCollectionTask::class, ['all_tables' => 1, 'selected_tables' => 'sys_log', 'number_of_days' => 1]],
            11 => $garbage('tx_testtablegarbagecollection_expire'),
            12 => $garbage('sys_history', -5),
            20 => $anonymize(180, 2),
            21 => $anonymize(180, 1),
            22 => $anonymize(30, 0),
            23 => $anonymize(180, 3),
            24 => $anonymize(0, 2),
            25 => $anonymize(180, 2, 'pages'),
            30 => $caches(Typo3DatabaseBackend::class),
            31 => $caches(SimpleFileBackend::class, NullBackend::class),
            32 => $caches(),
            40 => [RecyclerGarbageCollectionTask::class, ['number_of_days' => 30]],
            41 => [RecyclerGarbageCollectionTask::class, ['number_of_days' => 365]],
            42 => [RecyclerGarbageCollectionTask::class, []],
            50 => [FileStorageIndexingTask::class, ['file_storage' => 4]],
            51 => [FileStorageIndexingTask::class, ['file_storage' => 99]],
            52 => [FileStorageIndexingTask::class, []],
            60 => [FileStorageExtractionTask::class, ['file_storage' => 4, 'parameters' => ['max_file_count' => 2]]],
            61 => [FileStorageExtractionTask::class, ['file_storage' => 99]],
            62 => [FileStorageExtractionTask::class, []],
            70 => [OptimizeDatabaseTableTask::class, ['selected_tables' => 'sys_log,sys_history']],
            71 => [OptimizeDatabaseTableTask::class, []],
        ] as $uid => [$type, $fields]) {
            $connection->insert('tx_scheduler_task', $fields + [
                'uid' => $uid, 'pid' => 0, 'tasktype' => $type, 'nextexecution' => self::NOW + 100, 'description' => 'Task ' . $uid, 'parameters' => [],
                'execution_details' => ['start' => self::NOW - 7200, 'end' => 0, 'interval' => 3600, 'multiple' => false, 'cronCmd' => '', 'isNewSingleExecution' => false],
            ]);
        }
        if ($connection->getDatabasePlatform() instanceof PostgreSQLPlatform) {
            foreach (['sys_log', 'sys_history', 'sys_file', 'sys_file_metadata', 'sys_file_storage', 'tx_scheduler_task'] as $table) {
                $connection->executeStatement("SELECT setval(pg_get_serial_sequence('" . $table . "', 'uid'), (SELECT MAX(uid) FROM " . $table . '))');
            }
        }
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['uniqueIds'] = true;
        $environment['schema'] = StoredSchema::statements($this->get(ConnectionPool::class)->getConnectionForTable('cache_oracle'), 'cache_oracle');
        $environment['taskConfiguration'] = ['SC_OPTIONS' => ['scheduler' => $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['scheduler'] ?? []]];
        $environment['dataHandlerHooks']['processDatamapClass'] = array_values($GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processDatamapClass']);
        $environment['files'] = array_combine(array_keys(self::TREE), array_keys(self::TREE));
        $environment['fileTimes'] = self::TREE;
        $environment['links'] = self::LINKS;
        return $environment;
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('tx_scheduler_task');
        $tables = parent::observedTables();
        foreach ([
            'sys_history' => 'uid, tstamp, recuid', 'sys_http_report' => 'uuid, changed', 'tx_testtablegarbagecollection_expire' => 'uid, expire_field',
            'tx_testtablegarbagecollection_composite' => 'identifier, scope, tstamp', 'cache_oracle' => 'id, identifier, expires', 'cache_oracle_tags' => 'id, identifier, tag', 'cache_oracle_default' => 'id, identifier, expires',
            // Without the time at which a file was created: that is the time of the test
            'sys_file' => 'uid, pid, last_indexed, missing, storage, type, identifier, identifier_hash, folder_hash, extension, mime_type, name, sha1, size, modification_date',
            'sys_file_metadata' => 'uid, pid, file, title, width, height', 'sys_file_storage' => 'uid, is_online',
            'tx_scheduler_task' => 'uid, tasktype, selected_tables, number_of_days, all_tables, file_storage, parameters, disable, lastexecution_time, lastexecution_failure',
        ] as $table => $columns) {
            $columns = implode(', ', array_map($connection->quoteIdentifier(...), explode(', ', $columns)));
            $tables[$table] = $connection->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY 1')->fetchAllAssociative();
        }
        foreach ($tables['tx_scheduler_task'] as &$task) {
            $failure = @unserialize((string)$task['lastexecution_failure']);
            if (isset($failure['traceString'])) {
                $task['lastexecution_failure'] = serialize(array_replace($failure, ['file' => '', 'line' => 0, 'traceString' => '']));
            }
        }
        foreach (self::ROOTS as $root) {
            $tables['fileTree'][$root] = $this->tree($root);
        }
        return $tables;
    }

    private function tree(string $folder): array
    {
        $paths = [];
        foreach (scandir($this->instancePath . '/' . $folder) as $name) {
            $path = $folder . '/' . $name;
            $full = $this->instancePath . '/' . $path;
            if ($name === '.' || $name === '..') {
                continue;
            }
            if (is_link($full)) {
                $paths[] = $path . ' -> ' . readlink($full);
            } elseif (is_dir($full)) {
                array_push($paths, $path . '/', ...$this->tree($path));
            } else {
                $paths[] = $path;
            }
        }
        sort($paths);
        return $paths;
    }

    public static function scenarios(): \Generator
    {
        $at = ['at' => self::NOW];
        $command = static fn(string ...$tokens): array => ['COMMAND', implode(' ', $tokens), ['tokens' => $tokens] + $at];
        $run = static fn(int ...$uids): array => $command('scheduler:run', '-f', '-vv', ...array_map(static fn(int $uid): string => '--task=' . $uid, $uids));
        $each = static fn(int ...$uids): array => array_map($run, $uids);

        $login = [
            ['GET', 'https://localhost/typo3/login', ['compare' => false] + $at],
            ['POST', 'https://localhost/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                'login_status' => 'login', 'username' => 'admin', 'p_field' => '', 'userident' => self::PASSWORD, 'loginRefresh' => '', '__RequestToken' => '{requestToken}', 'commandLI' => '',
            ]] + $at],
            ['GET', 'https://localhost/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => 'https://localhost/typo3/login'], 'compare' => false] + $at],
        ];
        $save = static fn(string $type, array $fields, int|string $uid = 'NEW1'): array => [
            'POST', 'https://localhost/typo3/record/commit?token={token:/typo3/record/commit}',
            ['headers' => ['Referer' => 'https://localhost/typo3/main'], 'body' => ['redirect' => '/typo3/main', 'data' => ['tx_scheduler_task' => [$uid => $fields + [
                'pid' => '0', 'tasktype' => $type, 'execution_details' => ['start' => '2035-03-25T12:00:00', 'runningType' => '2', 'frequency' => '86400'],
            ]]]]] + $at,
        ];
        yield 'saved tasks' => [[...$login,
            $save(TableGarbageCollectionTask::class, ['all_tables' => '1', 'selected_tables' => 'sys_log', 'number_of_days' => '7']),
            $save(TableGarbageCollectionTask::class, ['selected_tables' => 'sys_history', 'number_of_days' => '40']),
            $save(TableGarbageCollectionTask::class, ['parameters' => ['allTables' => '0', 'table' => 'sys_history', 'numberOfDays' => '41']]),
            $save(TableGarbageCollectionTask::class, []),
            $save(IpAnonymizationTask::class, ['selected_tables' => 'sys_log', 'number_of_days' => '90', 'ip_mask' => '1']),
            $save(IpAnonymizationTask::class, ['parameters' => ['mask' => '1', 'table' => 'sys_log', 'numberOfDays' => '91']]),
            $save(OptimizeDatabaseTableTask::class, ['selected_tables' => ['pages', 'sys_log']]),
            $save(OptimizeDatabaseTableTask::class, ['selected_tables' => 'pages, ,sys_log']),
            $save(CachingFrameworkGarbageCollectionTask::class, ['cache_backends' => [Typo3DatabaseBackend::class, NullBackend::class]]),
            $save(CachingFrameworkGarbageCollectionTask::class, ['parameters' => ['selectedBackends' => [NullBackend::class]]]),
            $save(RecyclerGarbageCollectionTask::class, ['number_of_days' => '12']),
            $save(FileStorageIndexingTask::class, ['file_storage' => '4']),
            // Not the two for files without a storage: the default -1 is an error on MySQL, whose text differs
            $save(FileStorageExtractionTask::class, ['file_storage' => '4', 'max_file_count' => '5']),
            $save(IpAnonymizationTask::class, ['selected_tables' => 'sys_log'], 1),
            $command('scheduler:list'),
        ]];
        yield 'the list' => [[$command('scheduler:list')]];
        yield 'expired rows by the period of the table' => [$each(1, 4, 5, 6, 7, 8, 9)];
        yield 'expired rows by the days of the task' => [$each(3, 2, 11)];
        yield 'expired rows of all tables' => [$each(10, 10)];
        yield 'expired rows after the clock changed' => [$each(2, 1), [], ['SYS' => ['phpTimeZone' => 'Europe/Berlin']]];
        yield 'negative days' => [$each(12)];
        yield 'addresses' => [$each(23, 20, 22, 25)];
        yield 'addresses with the other mask' => [$each(21, 24)];
        $rows = [];
        foreach ([['a', -1], ['b', 0], ['c', 1], ['twice', -5], ['twice', 5], ['never', 1000000]] as $index => [$identifier, $offset]) {
            foreach (['cache_oracle', 'cache_oracle_default'] as $table) {
                $rows[] = "INSERT INTO $table (identifier, expires, content) VALUES ('$identifier', " . (self::NOW + $offset) . ", '')";
            }
            $rows[] = "INSERT INTO cache_oracle_tags (identifier, tag) VALUES ('$identifier', 'tag$index')";
        }
        $rows[] = "INSERT INTO cache_oracle_tags (identifier, tag) VALUES ('orphan', 'tag')";
        yield 'caches' => [[
            ['COMMAND', 'other backends', ['tokens' => ['scheduler:run', '-f', '--task=31', '--task=32'], 'sql' => $rows] + $at],
            $run(30),
        ]];
        yield 'recyclers' => [$each(41, 40, 42)];
        yield 'index of files' => [$each(51, 52, 50, 50)];
        yield 'metadata of files' => [$each(61, 62, 60, 60, 50, 60)];
        yield 'optimized tables' => [$each(70, 71)];
    }
}
