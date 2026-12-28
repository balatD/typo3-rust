<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Scheduler;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Scheduler\Task as CoreTask;
use TYPO3Tests\RustOracleTasks\Task\FailingTask;
use TYPO3Tests\RustOracleTasks\Task\LegacyTask;
use TYPO3Tests\RustOracleTasks\Task\NotingTask;
use TYPO3Tests\RustOracleTasks\Task\ProgressTask;

require_once __DIR__ . '/SchedulerOracleTest.php';

/**
 * Records the backend module of the scheduler with all its actions, the wizard for new tasks, the setup check, the forms
 * of tasks and groups, the system information in the toolbar, and what users without the rights get. The tasks are those
 * of `SchedulerOracleTest`.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/scheduler/oracle/ModuleOracleTest.php
 */
final class ModuleOracleTest extends SchedulerOracleTest
{
    protected const FIXTURE = '../../../scheduler/tests/fixtures/module.json';

    private const HTTPS = 'https://localhost';
    private const MODULE = '/typo3/module/scheduler';
    private const CORE_TASKS = 'forms of core tasks';
    /** The tasks of the scenarios, as a list of all is long; without an entry the first ones. */
    private const KEPT = [
        '' => [1, 2, 3, 5, 12, 21, 51],
        'list' => [],
        'list in Berlin' => [],
        'enable and disable' => [1, 2, 5, 12, 24, 51, 52],
        'stop' => [1, 14, 21, 25, 51, 52],
        'delete' => [1, 5, 21, 51, 52],
        'run' => [1, 2, 3, 4, 5, 6, 7, 12, 13, 14, 21, 22, 51, 52],
        'run on the next cron' => [1, 2, 4, 5, 11, 12, 21, 41, 51, 52],
        'groups' => [1, 5, 13],
        'groups by the browser' => [1, 5],
        'saving' => [1, 5, 6, 12],
        'forms' => [],
        'forms of tasks that are not readable' => [1, 51, 52],
        self::CORE_TASKS => [1],
    ];
    private const NATIVE = [
        CoreTask\CachingFrameworkGarbageCollectionTask::class, CoreTask\FileStorageExtractionTask::class, CoreTask\FileStorageIndexingTask::class, CoreTask\IpAnonymizationTask::class,
        CoreTask\OptimizeDatabaseTableTask::class, CoreTask\RecyclerGarbageCollectionTask::class, CoreTask\TableGarbageCollectionTask::class,
    ];
    private const XSS = '"><script>alert(1)</script>\'&';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'belog', 'beuser', 'scheduler'];

    protected function setUp(): void
    {
        parent::setUp();
        $pool = $this->get(ConnectionPool::class);
        $all = 'pages,tt_content,tx_scheduler_task,tx_scheduler_task_group';
        $rights = ['tables_select' => $all, 'tables_modify' => $all, 'db_mountpoints' => '1', 'pagetypes_select' => '1,4,254'];
        $connection = $pool->getConnectionForTable('be_groups');
        $connection->insert('be_groups', ['uid' => 5, 'pid' => 0, 'title' => 'Scheduler', 'groupMods' => 'web_layout,records,admin,scheduler,web_info'] + $rights);
        $connection->insert('be_groups', ['uid' => 6, 'pid' => 0, 'title' => 'One type', 'groupMods' => 'web_layout,records,scheduler', 'explicit_allowdeny' => 'tx_scheduler_task:tasktype:' . NotingTask::class] + $rights);
        // Far from the times of the others, as recordings of two systems are matched by the values in their pages
        $tasks = $pool->getConnectionForTable('tx_scheduler_task');
        $tasks->executeStatement('UPDATE tx_scheduler_task SET nextexecution = ' . (self::NOW + 9000) . ' WHERE uid = 11');
        $tasks->executeStatement('UPDATE tx_scheduler_task SET nextexecution = ' . (self::NOW + 18000) . ' WHERE uid IN (31, 32)');
        if (($kept = self::KEPT[$this->dataName()] ?? self::KEPT['']) !== []) {
            $tasks->executeStatement('DELETE FROM tx_scheduler_task WHERE uid < 100 AND uid NOT IN (' . implode(',', $kept) . ')');
        }
        if ($this->dataName() === self::CORE_TASKS) {
            $connection = $pool->getConnectionForTable('tx_scheduler_task');
            foreach ([...self::NATIVE, CoreTask\TableGarbageCollectionTask::class] as $index => $type) {
                $connection->insert('tx_scheduler_task', [
                    'uid' => 61 + $index, 'pid' => 0, 'tasktype' => $type, 'nextexecution' => self::NOW + 600, 'description' => 'Core', 'file_storage' => 1, 'number_of_days' => $index === 7 ? 30 : 0,
                    'execution_details' => ['start' => self::NOW, 'end' => 0, 'interval' => 3600, 'multiple' => false, 'cronCmd' => '', 'isNewSingleExecution' => false],
                    'parameters' => [], 'selected_tables' => $type === CoreTask\OptimizeDatabaseTableTask::class ? 'pages,be_users' : 'sys_log',
                ]);
            }
        }
        self::switchCli(false);
    }

    protected function tearDown(): void
    {
        self::switchCli(true);
        parent::tearDown();
    }

    protected function environment(): array
    {
        return ['cli' => false] + parent::environment();
    }

    private static function request(string $path, string $query = '', ?array $body = null, array $options = []): array
    {
        if ($body !== null) {
            // As a form sends them
            array_walk_recursive($body, static fn(mixed &$value): string => $value = (string)$value);
            $options['body'] = $body;
        }
        return [
            $body === null ? 'GET' : 'POST',
            self::HTTPS . $path . '?token={token:' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            $options + ['headers' => ['Referer' => self::HTTPS . '/typo3/main']],
        ];
    }

    private static function module(?array $action = null, string $query = ''): array
    {
        return self::request(self::MODULE, $query, $action === null ? null : ['action' => $action]);
    }

    private static function edit(string $query, ?array $body = null): array
    {
        return self::request('/typo3/record/edit', $query, $body);
    }

    private static function form(int|string $uid, string $query = ''): array
    {
        return self::edit('edit%5Btx_scheduler_task%5D%5B' . $uid . '%5D=edit&returnUrl=%2Ftypo3%2Fmodule%2Fscheduler' . $query);
    }

    private static function newForm(string $type, string $query = ''): array
    {
        return self::edit(http_build_query(['edit' => ['tx_scheduler_task' => ['new']], 'defVals' => ['tx_scheduler_task' => ['pid' => 0, 'tasktype' => $type]]]) . $query);
    }

    private static function save(int|string $uid, array $fields, string $button = '_savedok'): array
    {
        $isNew = !is_int($uid);
        $query = http_build_query(['edit' => ['tx_scheduler_task' => [$isNew ? 0 : $uid => $isNew ? 'new' : 'edit']], 'returnUrl' => self::MODULE]);
        return self::edit($query, ['data' => ['tx_scheduler_task' => [$uid => $fields + ($isNew ? ['pid' => 0] : [])]], $button => 1, 'doSave' => 1, 'closeDoc' => 0]);
    }

    /** The browser shows the form with the errors after each request; else the original logs them again. */
    private static function followed(array $steps): array
    {
        $all = [];
        foreach ($steps as $step) {
            array_push($all, $step, ['GET', $step[1], array_diff_key($step[2], ['body' => 0])]);
        }
        return $all;
    }

    private static function commit(array $body): array
    {
        return self::request('/typo3/record/commit', 'redirect=/typo3/main', $body);
    }

    private static function process(array $body): array
    {
        return self::request('/typo3/ajax/record/process', '', $body);
    }

    private static function wizard(array $query = []): array
    {
        return self::request('/typo3/ajax/scheduler/task/wizard/new', http_build_query($query));
    }

    /**
     * Each request two seconds after the one before, as the DataHandler repeats errors of the same second.
     */
    private static function session(string $user, array ...$parts): array
    {
        $login = [
            ['GET', self::HTTPS . '/typo3/login', ['compare' => false]],
            ['POST', self::HTTPS . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                'login_status' => 'login', 'username' => $user, 'p_field' => '', 'userident' => self::PASSWORD, 'loginRefresh' => '', '__RequestToken' => '{requestToken}', 'commandLI' => '',
            ]]],
            ['GET', self::HTTPS . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => self::HTTPS . '/typo3/login'], 'compare' => false]],
        ];
        $steps = array_merge($login, ...$parts);
        foreach ($steps as $index => &$step) {
            $step[2]['at'] = self::NOW + 2 * $index;
        }
        return $steps;
    }

    /** For the tokens in the page. */
    private static function unseen(array $step): array
    {
        $step[2]['compare'] = false;
        return $step;
    }

    private static function sql(string $statement, array $step): array
    {
        $step[2]['sql'][] = $statement;
        return $step;
    }

    public static function scenarios(): \Generator
    {
        $toolbar = self::request('/typo3/ajax/system-information/render');
        $check = self::request('/typo3/ajax/scheduler/setup-check');
        $settings = static fn(string $key, array $value): array => self::request('/typo3/ajax/usersettings/process', '', ['action' => 'set', 'key' => $key, 'value' => $value]);
        $hourly = ['runningType' => 2, 'frequency' => 3600, 'start' => '2035-03-25T12:00:00'];
        $berlin = ['SYS' => ['phpTimeZone' => 'Europe/Berlin', 'ddmmyy' => 'd.m.Y', 'hhmm' => 'H.i']];

        // The list
        $list = [
            self::module(),
            $settings('moduleData.scheduler', ['task-group-0' => 1, 'task-group-1' => 1, 'task-group-2' => 0, 'task-group-missing' => 1]),
            self::module(),
            self::module(null, 'action%5Bdelete%5D=1&action%5Bexecute%5D=1'),
            self::sql("UPDATE tx_scheduler_task SET oracle_note = '" . str_replace("'", "''", self::XSS) . "', description = '<b>bold</b>' WHERE uid = 1", self::module()),
            self::sql("UPDATE tx_scheduler_task_group SET groupName = '<i>name</i>', description = '<b>text</b>', color = '\"><b>' WHERE uid IN (2, 4)", self::module()),
            self::sql('UPDATE tx_scheduler_task_group SET deleted = 1', self::module()),
            self::sql('UPDATE tx_scheduler_task SET deleted = 1 WHERE uid NOT IN (51, 52)', self::module()),
            self::sql('UPDATE tx_scheduler_task SET deleted = 1', self::module()),
        ];
        yield 'list' => [self::session('admin', $list)];
        yield 'list in Berlin' => [self::session('admin', [$list[0], $check, $toolbar, self::form(4), self::form(41)]), [], $berlin];

        // The actions
        $toggle = array_map(static fn(mixed $uid): array => self::module(['toggleHidden' => $uid]), [1, 12, 2, 2, 5, 24, 51, 52, 999, -1, 'abc', '1abc', 0]);
        yield 'enable and disable' => [self::session('admin', $toggle, [self::module(['toggleHidden' => [1]]), self::request(self::MODULE, '', ['action' => 'toggleHidden'])])];
        yield 'stop' => [self::session('admin', array_map(static fn(mixed $uid): array => self::module(['stop' => $uid]), [21, 21, 1, 25, 14, 51, 52, 999, -1, 'abc']))];
        yield 'delete' => [self::session('admin', array_map(static fn(mixed $uid): array => self::module(['delete' => $uid]), [1, 1, 21, 51, 52, 5, 999, -1, 'abc']))];
        $execute = array_map(static fn(mixed $uids): array => self::module(['execute' => $uids]), [1, 12, '5,6', '3,4,7', 21, 22, '51,52,999', '2,2', ',', 'abc', '-1', '1; DROP', 14, 13]);
        yield 'run' => [self::session('admin', $execute, [$check, $toolbar])];
        yield 'run without message' => [self::session('admin', [
            self::sql("UPDATE tx_scheduler_task SET parameters = '{\"way\":\"silent\"}' WHERE uid = 3", self::module(['execute' => 3])),
            self::sql("UPDATE tx_scheduler_task SET parameters = '{\"way\":\"unexpected\"}' WHERE uid = 3", self::module(['execute' => 3])),
            self::sql("UPDATE tx_scheduler_task SET parameters = '{\"way\":\"error\"}' WHERE uid = 3", self::module(['execute' => '3,1'])),
            // The original runs forever when it starts such a task again on SQLite, where the text is no blob
            self::sql("UPDATE tx_scheduler_task SET parameters = '{\"way\":\"stopped\"}' WHERE uid = 3", self::module(['execute' => 3])),
            self::module(),
        ])];
        yield 'run on the next cron' => [self::session('admin', array_map(static fn(mixed $uids): array => self::module(['scheduleCron' => $uids]), [1, '12,2', 11, '4,5', 41, '51,52,999', 21, ',', 'abc']))];
        yield 'groups' => [self::session('admin', [
            self::module(['group' => ['uid' => 1, 'hidden' => 1]]),
            self::module(['group' => ['uid' => 3, 'hidden' => 0]]),
            self::module(['group' => ['uid' => 1]]),
            self::module(['group' => ['uid' => 2, 'hidden' => 5]]),
            self::module(['group' => ['uid' => 2, 'hidden' => 'abc']]),
            self::module(['group' => ['uid' => 999, 'hidden' => 1]]),
            self::module(['group' => 'text']),
            self::module(['groupRemove' => 4]),
            self::module(['groupRemove' => 1]),
            self::module(['groupRemove' => 999]),
            self::module(['groupRemove' => '2 OR 1=1']),
            // The order in which the actions win
            self::module(['groupRemove' => 3, 'delete' => 1, 'group' => ['uid' => 3, 'hidden' => 1], 'execute' => 1, 'toggleHidden' => 0]),
        ])];
        yield 'groups by the browser' => [self::session('admin', [
            self::module(),
            self::process(['data' => ['tx_scheduler_task_group' => ['NEWabcde' => ['pid' => 0, 'groupName' => 'From the module']]]]),
            self::process(['data' => ['tx_scheduler_task_group' => ['NEWabcde' => ['pid' => 0, 'groupName' => 'Hourly']]]]),
            self::module(),
            self::process(['cmd' => ['tx_scheduler_task_group' => [1 => ['move' => ['action' => 'paste', 'target' => 0, 'update' => ['colPos' => 0, 'sys_language_uid' => 0]]]]]]),
            self::process(['cmd' => ['tx_scheduler_task_group' => [1 => ['move' => ['action' => 'paste', 'target' => -2, 'update' => ['colPos' => 0, 'sys_language_uid' => 0]]]]]]),
            self::module(),
            self::edit('edit%5Btx_scheduler_task_group%5D%5B0%5D=new&defVals%5Btx_scheduler_task_group%5D%5BgroupName%5D=Prepared'),
            self::edit('edit%5Btx_scheduler_task_group%5D%5B2%5D=edit&columnsOnly%5Btx_scheduler_task_group%5D%5B0%5D=groupName&columnsOnly%5Btx_scheduler_task_group%5D%5B1%5D=color&columnsOnly%5Btx_scheduler_task_group%5D%5B2%5D=description'),
            self::edit('edit%5Btx_scheduler_task_group%5D%5B2%5D=edit', ['data' => ['tx_scheduler_task_group' => [2 => ['groupName' => 'Hourly & more', 'color' => '#2671d9', 'description' => self::XSS]]], '_savedok' => 1, 'doSave' => 1, 'closeDoc' => 0]),
            self::module(),
        ])];

        yield 'wizard' => [self::session('admin', [
            self::unseen(self::module()),
            self::wizard(),
            self::wizard(['returnUrl' => self::MODULE . '?x=1&y=2', 'defaultValues' => ['task_group' => 2]]),
            self::wizard(['returnUrl' => 'https://evil.example/', 'defaultValues' => ['pid' => 5, 'tasktype' => 'other', 'description' => self::XSS]]),
            self::wizard(['returnUrl' => 'javascript:alert(1)']),
            self::wizard(['defaultValues' => 'text']),
            self::request('/typo3/ajax/scheduler/task/wizard/new', '', ['returnUrl' => self::MODULE]),
        ])];

        $lastRun = static fn(?array $run): array => $run === null
            ? self::sql("DELETE FROM sys_registry WHERE entry_namespace = 'tx_scheduler'", $check)
            : self::sql("INSERT INTO sys_registry (entry_namespace, entry_key, entry_value) VALUES ('tx_scheduler', 'lastRun', '" . serialize($run) . "')", self::sql("DELETE FROM sys_registry WHERE entry_namespace = 'tx_scheduler'", $check));
        $checks = [];
        foreach ([
            null, ['start' => self::NOW - 100, 'end' => self::NOW - 90, 'type' => 'cron'], ['start' => self::NOW - 90000, 'end' => self::NOW - 80, 'type' => 'manual'],
            ['start' => self::NOW - 40000000, 'end' => self::NOW, 'type' => 'cli-by-id'], ['start' => self::NOW, 'end' => self::NOW, 'type' => 'cron'],
            ['start' => 0, 'end' => 0, 'type' => ''], [],
        ] as $run) {
            array_push($checks, $lastRun($run), $toolbar);
        }
        yield 'setup check' => [self::session('admin', [self::unseen(self::module())], $checks, [
            self::sql('UPDATE tx_scheduler_task SET deleted = 1', $toolbar), self::request('/typo3/ajax/scheduler/setup-check', '', ['a' => 1]),
        ])];

        // The forms
        yield 'forms' => [self::session('admin', array_map(self::form(...), [1, 2, 3, 4, 5, 6, 7, 11, 12, 21, 22, 31, 32, 41, 14, 999]))];
        yield 'forms of tasks that are not readable' => [self::session('admin', [
            self::form(51), self::form(52), self::sql("UPDATE tx_scheduler_task SET tasktype = '" . str_replace("'", "''", self::XSS) . "' WHERE uid = 51", self::form(51)), self::module(),
        ])];
        yield 'forms of commands' => [self::session('admin', array_map(
            static fn(array $parameters): array => self::sql("UPDATE tx_scheduler_task SET parameters = '" . str_replace("'", "''", json_encode($parameters)) . "' WHERE uid = 5", self::form(5)),
            [
                ['commandIdentifier' => 'oracle:note', 'arguments' => [], 'options' => [], 'optionValues' => []],
                ['commandIdentifier' => 'oracle:note', 'arguments' => ['name' => 'a b', 'more' => ['c', 'd e']], 'options' => ['flag' => true, 'maybe' => true], 'optionValues' => ['flag' => true, 'maybe' => 'it\'s']],
                ['commandIdentifier' => 'oracle:note', 'arguments' => ['name' => 'A'], 'options' => ['level' => true], 'optionValues' => ['level' => null]],
                ['commandIdentifier' => 'oracle:note', 'arguments' => ['name' => 'x'], 'options' => ['tag' => true], 'optionValues' => ['tag' => '1,2']],
            ],
        ))];
        yield 'new forms' => [self::session('admin', array_map(self::newForm(...), [NotingTask::class, FailingTask::class, LegacyTask::class, 'oracle:note', 'oracle:forbidden', 'unknown:type', '', self::XSS]), [
            self::edit('edit%5Btx_scheduler_task%5D%5B0%5D=new'),
            self::newForm(NotingTask::class, '&defVals%5Btx_scheduler_task%5D%5Btask_group%5D=2&defVals%5Btx_scheduler_task%5D%5Bdescription%5D=' . rawurlencode(self::XSS)),
            self::newForm(NotingTask::class, '&returnUrl=https%3A%2F%2Fevil.example%2F'),
        ])];
        yield 'forms with debug information' => [self::session('admin', [self::newForm(CoreTask\FileStorageExtractionTask::class), self::newForm('oracle:note')]), [], ['BE' => ['debug' => true]]];
        yield 'new forms of core tasks' => [self::session('admin', array_map(self::newForm(...), self::NATIVE), [self::newForm(CoreTask\TableGarbageCollectionTask::class, '&defVals%5Btx_scheduler_task%5D%5Bselected_tables%5D=sys_log')])];
        yield self::CORE_TASKS => [self::session('admin', [self::module()], array_map(self::form(...), [61, 62, 63, 64, 65, 66, 67, 68]))];

        // Saving
        $data = static fn(string $type, array $fields = []): array => $fields + ['tasktype' => $type, 'task_group' => 0, 'priority' => 100, 'disable' => 0, 'execution_details' => $hourly + ['multiple' => 0, 'end' => '']];
        $note = $data(NotingTask::class, ['oracle_note' => 'From the form', 'description' => self::XSS]);
        $console = $data('oracle:note', ['parameters' => ['arguments' => ['name' => 'Form', 'more' => 'a,b'], 'options' => ['flag' => 1, 'level' => 0, 'tag' => 1], 'optionValues' => ['level' => 'low', 'tag' => 'x,y']]]);
        yield 'saving' => [self::session('admin', [
            self::save('NEW1', $note),
            self::save('NEW1', $console, '_saveandclosedok'),
            self::save('NEW1', $data(LegacyTask::class, ['task_group' => 1, 'priority' => 150]), '_savedoknew'),
            self::save('NEW1', $data(FailingTask::class, ['execution_details' => ['runningType' => 1, 'start' => '2035-03-25T12:00:00', 'frequency' => '']])),
            self::save(1, ['description' => 'Changed', 'task_group' => 2, 'priority' => 50] + $note),
            self::save(5, $console),
            self::save(12, $data(NotingTask::class, ['execution_details' => ['frequency' => '*/20 * * * *', 'end' => '2035-04-01T00:00:00', 'multiple' => 1] + $hourly])),
            // Another type for an existing task
            self::save(6, $note),
            self::edit('edit%5Btx_scheduler_task%5D%5B1%5D=edit&returnUrl=%2Ftypo3%2Fmodule%2Fscheduler', ['closeDoc' => 1]),
            self::module(),
        ])];
        yield 'refused saving' => [self::session('admin', self::followed([
            self::save('NEW1', ['execution_details' => ['frequency' => ''] + $hourly] + $note),
            self::save('NEW1', ['execution_details' => ['frequency' => '<b>61</b> * * * *'] + $hourly] + $note),
            self::save('NEW1', ['execution_details' => ['start' => ''] + $hourly] + $note),
            self::save(1, ['execution_details' => ['end' => '2001-01-01T00:00:00'] + $hourly] + $note),
            self::save('NEW1', ['tasktype' => 'unknown:type'] + $note),
            self::save('NEW1', ['tasktype' => 'oracle:forbidden'] + $note),
            self::save('NEW1', ['tasktype' => self::XSS] + $note),
            self::save('NEW1', ['parameters' => ['arguments' => ['name' => '']]] + $console),
            self::save(21, $note),
        ]), [self::module()])];

        // Users who are no administrators (any more), with tokens that are still valid
        $forbidden = [
            self::module(),
            ...array_map(self::module(...), [['toggleHidden' => 1], ['stop' => 21], ['execute' => 1], ['scheduleCron' => 1], ['group' => ['uid' => 1, 'hidden' => 1]], ['delete' => 1], ['groupRemove' => 1]]),
            self::wizard(),
            $check,
            $toolbar,
            self::form(1),
            self::newForm(NotingTask::class),
            self::edit('edit%5Btx_scheduler_task_group%5D%5B1%5D=edit'),
            self::save('NEW1', $note),
            self::save(1, $note),
            self::save(5, $console),
            self::commit(['data' => ['tx_scheduler_task' => ['NEW1' => ['pid' => 0] + $note, 1 => ['nextexecution' => 1, 'disable' => 0, 'execution_details' => '{}']]]]),
            self::commit(['data' => ['tx_scheduler_task' => ['NEW1' => ['pid' => 1] + $console]]]),
            self::commit(['cmd' => ['tx_scheduler_task' => [1 => ['delete' => 1], 2 => ['copy' => 1], 3 => ['move' => 1]]]]),
            self::process(['data' => ['tx_scheduler_task_group' => ['NEW1' => ['pid' => 0, 'groupName' => 'Mine'], 1 => ['hidden' => 1]]]]),
            self::process(['cmd' => ['tx_scheduler_task_group' => [1 => ['delete' => 1], 2 => ['move' => -1]]]]),
            self::request('/typo3/module/content/records', 'id=0'),
            self::request('/typo3/module/content/records', 'id=0&table=tx_scheduler_task'),
        ];
        $pages = [self::unseen(self::module()), self::unseen(self::request('/typo3/module/content/records', 'id=0'))];
        foreach (['with the module' => '5', 'with one type of tasks' => '6', 'without the module' => '1', 'without groups' => ''] as $name => $groups) {
            $forbidden[0] = self::sql("UPDATE be_users SET admin = 0, usergroup = '" . $groups . "' WHERE uid = 1", self::module());
            yield 'user ' . $name => [self::session('admin', $pages, $forbidden)];
        }
        // The record list of an administrator
        yield 'record list' => [self::session('admin', [
            self::request('/typo3/module/content/records', 'id=0'), self::request('/typo3/module/content/records', 'id=0&table=tx_scheduler_task'), self::request('/typo3/module/content/records', 'id=0&table=tx_scheduler_task_group'),
            self::request('/typo3/module/content/records', 'id=0&table=tx_scheduler_task_group&edit%5Btx_scheduler_task%5D%5B1%5D=edit'),
        ])];
        yield 'invalid tokens' => [self::session('admin', [self::unseen(self::module())], array_map(static function (array $step): array {
            $step[1] = preg_replace('/\{token:[^}]+\}/', '0123456789abcdef', $step[1]);
            return $step;
        }, [self::module(['delete' => 1]), self::wizard(), $check, self::save(1, $note)]))];
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $scenarios = json_decode((string)file_get_contents(__DIR__ . '/../tests/fixtures/module.json'))->scenarios;
        $step = static fn(string $scenario, int $number): \stdClass => $scenarios->{$scenario}->steps[$number + 3];
        $body = static fn(string $scenario, int $number): string => $step($scenario, $number)->response->body;
        $task = static fn(\stdClass $step, int $uid): \stdClass => array_column($step->database->tx_scheduler_task, null, 'uid')[$uid];
        foreach ([
            'groups are collapsed' => substr_count($body('list', 2), 'panel-collapse collapse "') > substr_count($body('list', 0), 'panel-collapse collapse "'),
            'a task is disabled' => $task($step('enable and disable', 0), 1)->disable === 1,
            'a task is enabled' => $task($step('enable and disable', 1), 12)->disable === 0,
            'a task is stopped' => $task($step('stop', 0), 21)->serialized_executions === '',
            'a task is deleted' => $task($step('delete', 0), 1)->deleted === 1 && $task($step('delete', 2), 21)->deleted === 0,
            'a task has run' => str_contains(json_encode($step('run', 0)->database->sys_registry), 'rust_oracle_tasks') && $task($step('run', 0), 1)->lastexecution_context === 'BE',
            'a failure is shown' => str_contains($body('run', 3), 'It &lt;b&gt;failed&lt;/b&gt;'),
            'a task waits for cron' => $task($step('run on the next cron', 0), 1)->nextexecution === self::NOW + 6,
            'a group is hidden' => str_contains($body('groups', 0), 'badge badge-secondary'),
            'the wizard offers tasks' => str_contains($body('wizard', 1), 'NotingTask') && !str_contains($body('wizard', 1), 'oracle:forbidden'),
            'tasks are saved' => count($step('saving', 3)->database->tx_scheduler_task) === count($step('saving', 0)->database->tx_scheduler_task) + 3,
            'tasks are refused' => count($step('refused saving', 14)->database->tx_scheduler_task) === count($step('refused saving', 0)->database->tx_scheduler_task),
            'errors are escaped' => str_contains($body('refused saving', 13), '&lt;script&gt;alert(1)'),
            'the form of a command' => str_contains($body('forms', 4), 'optionValues'),
            'the user has lost the rights' => json_encode($step('user with the module', 25)->database->tx_scheduler_task) === json_encode($step('user with the module', 0)->database->tx_scheduler_task),
        ] as $what => $achieved) {
            if (!$achieved) {
                throw new \RuntimeException('The recording does not show: ' . $what, 1766900000);
            }
        }
    }
}
