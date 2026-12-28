<?php

/*
 * Records the scheduler: tasks the DataHandler saves or refuses, and the commands `scheduler:run`,
 * `scheduler:execute` and `scheduler:list`.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/scheduler/oracle/SchedulerOracleTest.php
 */

declare(strict_types=1);

namespace TYPO3\CMS\Scheduler {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

namespace TYPO3\CMS\Scheduler\Domain\Repository {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

namespace TYPO3\CMS\Scheduler\CronCommand {
    function strtotime(string $text, ?int $base = null): int|false
    {
        return \strtotime($text, $base ?? $GLOBALS['EXEC_TIME']);
    }
}

namespace TYPO3\CMS\Scheduler\Service {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

namespace TYPO3\CMS\Scheduler\Command {
    /**
     * Somebody presses CTRL+C at the second table.
     */
    function sleep(int $seconds): int
    {
        static $naps = 0;
        if (++$naps % 2 === 0) {
            throw new \RuntimeException('The watch is over', 1767000000);
        }
        return 0;
    }
}

namespace TYPO3\CMS\RustOracle\Scheduler {

    use TYPO3\CMS\Core\Database\Connection;
    use TYPO3\CMS\Core\Database\ConnectionPool;
    use TYPO3\CMS\RustOracle\Backend\BackendModulesOracleTest;
    use TYPO3Tests\RustOracleTasks\Task\FailingTask;
    use TYPO3Tests\RustOracleTasks\Task\LegacyTask;
    use TYPO3Tests\RustOracleTasks\Task\NotingTask;
    use TYPO3Tests\RustOracleTasks\Task\ProgressTask;

    require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';
    require_once __DIR__ . '/../../backend/oracle/Clock.php';
    foreach (['Task/NotingTask', 'Task/LegacyTask', 'Task/ProgressTask', 'Task/FailingTask', 'Command/NotingCommand', 'Command/ForbiddenCommand'] as $class) {
        require_once __DIR__ . '/Extensions/rust_oracle_tasks/Classes/' . $class . '.php';
    }

    final class SchedulerOracleTest extends BackendModulesOracleTest
    {
        protected const FIXTURE = '../../../scheduler/tests/fixtures/scheduler.json';

        protected array $coreExtensionsToLoad = ['fluid_styled_content', 'scheduler'];

        protected array $testExtensionsToLoad = ['crates/scheduler/oracle/Extensions/rust_oracle_tasks'];

        /** Half an hour after the clocks changed in Berlin; in the past the cookies have expired. */
        private const NOW = 2058399000;

        protected function setUp(): void
        {
            parent::setUp();
            $connection = $this->get(ConnectionPool::class)->getConnectionForTable('tx_scheduler_task');
            foreach ([[1, 'Nightly', 2, 0, 0, '#ff8700'], [2, 'Hourly', 1, 0, 0, ''], [3, 'Hidden', 3, 1, 0, ''], [4, 'Deleted', 4, 0, 1, '']] as [$uid, $name, $sorting, $hidden, $deleted, $color]) {
                $connection->insert('tx_scheduler_task_group', ['uid' => $uid, 'pid' => 0, 'groupName' => $name, 'description' => 'About ' . $name, 'sorting' => $sorting, 'hidden' => $hidden, 'deleted' => $deleted, 'color' => $color]);
            }
            $hourly = ['start' => self::NOW - 7200, 'end' => 0, 'interval' => 3600, 'multiple' => false, 'cronCmd' => '', 'isNewSingleExecution' => false];
            $single = ['interval' => 0, 'isNewSingleExecution' => false] + $hourly;
            $command = ['commandIdentifier' => 'oracle:note', 'arguments' => ['name' => 'World'], 'options' => ['flag' => true, 'level' => true, 'tag' => true, 'maybe' => false, 'code' => false], 'optionValues' => ['flag' => true, 'level' => 'it\'s high', 'tag' => ['a', 'b c'], 'maybe' => null, 'code' => 0]];
            $run = static fn(int ...$starts): string => serialize($starts);
            $failure = serialize(['code' => 1234, 'message' => '100% <b>Boom</b>']);
            $tasks = [
                // Due
                1 => [NotingTask::class, $hourly, ['oracle_note' => 'one', 'parameters' => ['times' => 3], 'priority' => 50]],
                2 => [NotingTask::class, $single, ['oracle_note' => 'two', 'priority' => 150, 'task_group' => 1, 'description' => 'Only <once>']],
                3 => [FailingTask::class, $hourly, ['parameters' => ['way' => 'exception'], 'task_group' => 1]],
                4 => [FailingTask::class, ['cronCmd' => '30 2 * * *', 'interval' => 0] + $hourly, ['task_group' => 2]],
                5 => ['oracle:note', ['cronCmd' => '*/20 * * * *', 'interval' => 0] + $hourly, ['parameters' => $command, 'task_group' => 2]],
                6 => ['oracle:note', $hourly, ['parameters' => ['options' => ['code' => true], 'optionValues' => ['code' => '7']] + $command]],
                7 => [LegacyTask::class, $hourly, ['parameters' => ['oracle_note' => 'legacy', 'times' => 2, 'unknown' => 1], 'description' => 'In the JSON']],
                // Not due: later, disabled, in a hidden group, deleted, without a time
                11 => [NotingTask::class, $hourly, ['nextexecution' => self::NOW + 100, 'task_group' => 4]],
                12 => [NotingTask::class, $hourly, ['disable' => 1, 'oracle_note' => 'disabled']],
                13 => [NotingTask::class, $hourly, ['task_group' => 3]],
                14 => [NotingTask::class, $hourly, ['deleted' => 1]],
                15 => [NotingTask::class, $hourly, ['nextexecution' => 0, 'oracle_note' => 'column', 'parameters' => ['oracle_note' => 'JSON']]],
                // Running
                21 => [ProgressTask::class, $hourly, ['serialized_executions' => $run(self::NOW - 60), 'priority' => 10]],
                22 => [NotingTask::class, ['multiple' => true] + $hourly, ['serialized_executions' => $run(self::NOW - 60), 'oracle_note' => 'parallel']],
                23 => [NotingTask::class, $hourly, ['serialized_executions' => $run(self::NOW - 86401, self::NOW - 90000), 'oracle_note' => 'dead']],
                24 => [NotingTask::class, $hourly, ['serialized_executions' => $run(self::NOW - 90000, self::NOW - 30), 'disable' => 1]],
                25 => [NotingTask::class, $hourly, ['serialized_executions' => $run(self::NOW - 90000, self::NOW - 30), 'nextexecution' => self::NOW + 200]],
                // Failed before
                31 => [NotingTask::class, $hourly, ['nextexecution' => self::NOW + 300, 'lastexecution_failure' => $failure]],
                32 => [NotingTask::class, $hourly, ['nextexecution' => self::NOW + 300, 'lastexecution_failure' => 's:4:"oops";', 'task_group' => 3]],
                // The end of the time in which it runs
                41 => [NotingTask::class, ['end' => self::NOW + 600] + $hourly, ['oracle_note' => 'last']],
                // Not readable
                51 => ['unknown:type', $hourly, ['nextexecution' => self::NOW + 400]],
                52 => ['', $hourly, ['nextexecution' => self::NOW + 400, 'serialized_task_object' => 'O:22:"Vendor\\Old\\CleanUpTask":1:{}']],
            ];
            foreach ($tasks as $uid => [$type, $execution, $fields]) {
                $row = $fields + [
                    'uid' => $uid, 'pid' => 0, 'tasktype' => $type, 'nextexecution' => self::NOW - 600 + $uid, 'execution_details' => $execution,
                    'description' => 'Task ' . $uid, 'priority' => 100, 'parameters' => [], 'serialized_executions' => '',
                ];
                $connection->insert('tx_scheduler_task', $row, ['serialized_executions' => Connection::PARAM_LOB, 'serialized_task_object' => Connection::PARAM_LOB]);
            }
            if ($connection->getDatabasePlatform() instanceof \Doctrine\DBAL\Platforms\PostgreSQLPlatform) {
                $connection->executeStatement("SELECT setval(pg_get_serial_sequence('tx_scheduler_task', 'uid'), 100)");
            } else {
                $connection->insert('tx_scheduler_task', ['uid' => 100, 'pid' => 0, 'deleted' => 1]);
            }
        }

        protected function environment(): array
        {
            $environment = parent::environment();
            $environment['uniqueIds'] = true;
            $environment['taskConfiguration'] = ['SC_OPTIONS' => ['scheduler' => $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['scheduler']]];
            $environment['dataHandlerHooks']['processDatamapClass'] = array_values($GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processDatamapClass']);
            return $environment;
        }

        protected function observedTables(): array
        {
            $tables = parent::observedTables();
            $connection = $this->get(ConnectionPool::class)->getConnectionForTable('tx_scheduler_task');
            foreach (['tx_scheduler_task', 'sys_history'] as $table) {
                $tables[$table] = $connection->executeQuery('SELECT * FROM ' . $connection->quoteIdentifier($table) . ' ORDER BY uid')->fetchAllAssociative();
            }
            foreach ($tables['tx_scheduler_task'] as &$task) {
                // File, line and trace are those of PHP
                $failure = @unserialize((string)$task['lastexecution_failure']);
                if (isset($failure['traceString'])) {
                    $task['lastexecution_failure'] = serialize(array_replace($failure, ['file' => '', 'line' => 0, 'traceString' => '']));
                }
            }
            return $tables;
        }

        private static function steps(string $user, array $steps): array
        {
            $at = ['at' => self::NOW];
            return [
                ['GET', 'https://localhost/typo3/login', ['compare' => false] + $at],
                ['POST', 'https://localhost/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                    'login_status' => 'login', 'username' => $user, 'p_field' => '', 'userident' => self::PASSWORD, 'loginRefresh' => '', '__RequestToken' => '{requestToken}', 'commandLI' => '',
                ]] + $at],
                ['GET', 'https://localhost/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => 'https://localhost/typo3/login'], 'compare' => false] + $at],
                ...self::browsed($steps),
            ];
        }

        /**
         * A second between the requests, whose errors a module shows after each.
         */
        private static function browsed(array $steps): array
        {
            $all = [];
            foreach ($steps as $index => $step) {
                $step[2]['at'] += 2 * $index;
                if (isset($step[2]['body'])) {
                    // As a form sends them
                    array_walk_recursive($step[2]['body'], static fn(mixed &$value): string => $value = (string)$value);
                }
                array_push($all, $step, ['GET', 'https://localhost/typo3/module/content/records?token={token:/typo3/module/content/records}&id=1', ['headers' => ['Referer' => 'https://localhost/typo3/main'], 'compare' => false, 'at' => $step[2]['at'] + 1]]);
            }
            return $all;
        }

        public static function scenarios(): \Generator
        {
            $at = ['at' => self::NOW];
            $commit = static fn(array $body): array => [
                'POST', 'https://localhost/typo3/record/commit?token={token:/typo3/record/commit}',
                ['headers' => ['Referer' => 'https://localhost/typo3/main'], 'body' => $body + ['redirect' => '/typo3/main']] + $at,
            ];
            $save = static fn(array $fields, int|string $uid = 'NEW1'): array => $commit(['data' => ['tx_scheduler_task' => [$uid => $fields + ($uid === 'NEW1' ? ['pid' => 0] : [])]]]);
            $command = static fn(string ...$tokens): array => ['COMMAND', implode(' ', $tokens), ['tokens' => $tokens] + $at];
            $note = ['tasktype' => NotingTask::class, 'oracle_note' => 'new'];
            $start = ['start' => '2035-03-25T12:00:00'];
            $hourly = ['runningType' => 2, 'frequency' => '3600'] + $start;
            $console = ['tasktype' => 'oracle:note', 'execution_details' => $hourly];

            $saved = [
                $save($note + ['execution_details' => $hourly, 'description' => 'Every hour', 'task_group' => 1]),
                $save($note + ['execution_details' => ['frequency' => '*/20 * * * *', 'end' => '2035-04-01', 'multiple' => 1] + $hourly, 'task_group' => 'tx_scheduler_task_group_2']),
                $save($note + ['execution_details' => ['runningType' => 1] + $start, 'disable' => 1]),
                $save($note + ['execution_details' => json_encode($hourly), 'parameters' => '{"times":5}']),
                $save(['tasktype' => LegacyTask::class, 'execution_details' => $hourly, 'parameters' => ['oracle_note' => 'legacy']]),
                $save(['tasktype' => FailingTask::class, 'parameters' => ['way' => 'exception', 'other' => 'x']] + $hourly),
                // The start is a date in the past, a number
                $save($note + ['execution_details' => ['start' => '2035-01-01 02:30'] + $hourly]),
                $save($note + ['execution_details' => ['start' => (string)(self::NOW - 90)] + $hourly]),
                $save($console + ['parameters' => ['arguments' => ['name' => 'A', 'more' => 'b, c', 'unknown' => 'x'], 'options' => ['flag' => '1', 'tag' => '1', 'unknown' => '1'], 'optionValues' => ['tag' => 'd,e', 'level' => 'x']]]),
                $save($console + ['parameters' => ['arguments' => ['name' => 'A'], 'options' => ['level' => '0'], 'optionValues' => ['level' => '']]]),
                $command('scheduler:list'),
                $command('scheduler:list', '--group=0', '-g', '2', '--ansi'),
            ];
            $refused = [
                $save($note),
                $save($note + ['execution_details' => ['start' => 'no date'] + $hourly]),
                $save($note + ['execution_details' => ['end' => 'no date'] + $hourly]),
                $save($note + ['execution_details' => ['start' => 'no date', 'end' => (string)self::NOW] + $hourly]),
                $save($note + ['execution_details' => ['end' => '2035-03-24'] + $hourly]),
                $save($note + ['execution_details' => ['runningType' => 3] + $hourly]),
                $save($note + ['execution_details' => ['frequency' => ' '] + $hourly]),
                $save($note + ['execution_details' => ['frequency' => '* * * *'] + $hourly]),
                $save($note + ['execution_details' => ['frequency' => '61 * * * *'] + $hourly]),
                $save(['execution_details' => $hourly, 'tasktype' => 'unknown:type']),
                $save(['execution_details' => $hourly, 'tasktype' => 'oracle:forbidden']),
                $save(['execution_details' => $hourly, 'tasktype' => 'Vendor\\Missing']),
                $save($console + ['parameters' => ['arguments' => ['name' => ' ']]]),
                $save($console + ['parameters' => ['arguments' => ['name' => 'A'], 'options' => ['level' => '1', 'tag' => '1'], 'optionValues' => ['level' => '', 'tag' => 'a,,b']]]),
            ];
            $changed = [
                $save($note + ['execution_details' => $hourly, 'description' => 'Changed'], 1),
                // Without the type the parameters are lost
                $save(['execution_details' => $hourly, 'description' => 'Without type'], 7),
                $save($note + ['execution_details' => $hourly], 3),
                $save(['tasktype' => 'oracle:note', 'execution_details' => $hourly, 'parameters' => ['arguments' => ['name' => 'B']]], 6),
                $save(['description' => 'Only this'], 2),
                $save($note + ['execution_details' => $hourly, 'description' => 'Running'], 21),
                // What the scheduler itself changes
                $save(['nextexecution' => self::NOW + 5000, 'disable' => 1, 'execution_details' => json_encode($hourly)], 4),
                $save($note + ['execution_details' => $hourly], 51),
                $save($note + ['execution_details' => $hourly], 999),
                $commit(['cmd' => ['tx_scheduler_task' => [5 => ['delete' => 1], 6 => ['copy' => 0]]]]),
                $commit(['data' => ['tx_scheduler_task_group' => ['NEW2' => ['pid' => 0, 'groupName' => 'A new group'], 3 => ['hidden' => 0]]]]),
            ];
            yield 'saved tasks' => [self::steps('admin', $saved)];
            yield 'saved tasks in Berlin' => [self::steps('admin', $saved), [], ['SYS' => ['phpTimeZone' => 'Europe/Berlin']]];
            yield 'refused tasks' => [self::steps('admin', $refused)];
            yield 'changed tasks' => [self::steps('admin', $changed)];
            yield 'tasks of an editor' => [self::steps('editor', [$saved[0], $changed[0], $changed[6], $changed[9], $changed[10]])];

            yield 'due tasks' => [[
                $command('scheduler:list'),
                $command('scheduler:run', '-vv'),
                $command('scheduler:list', '-g0'),
                $command('scheduler:run'),
                ['COMMAND', 'an hour later', ['tokens' => ['scheduler:run', '-v'], 'at' => self::NOW + 3600]],
                ['COMMAND', 'a day later', ['tokens' => ['scheduler:run', '-q'], 'at' => self::NOW + 90000]],
            ]];
            yield 'due tasks in Berlin' => [[
                $command('scheduler:run', '-vv', '--ansi'),
                $command('scheduler:list', '--ansi'),
            ], [], ['SYS' => ['phpTimeZone' => 'Europe/Berlin']]];
            yield 'a short maximal life' => [[$command('scheduler:run', '--task=25', '-vv')], [], ['EXTENSIONS' => ['scheduler' => ['maxLifetime' => '1']]]];
            yield 'named tasks' => [[
                $command('scheduler:run', '--task=12', '-vv'),
                $command('scheduler:run', '--task=1', '-i', '2', '-vv'),
                $command('scheduler:run', '--task=11', '--task=1', '-vv'),
                $command('scheduler:run', '--task=11', '-f', '--task=12', '-vv'),
                $command('scheduler:run', '--task=abc', '--task', '-vv'),
                $command('scheduler:run', '--task=999', '-f'),
                $command('scheduler:run', '--task=51', '-f'),
                $command('scheduler:run', '--task=51'),
                $command('scheduler:run', '--task=14', '-vv'),
                $command('scheduler:run', '--task=13', '-vv'),
                $command('scheduler:run', '--task=22', '--task=25', '--stop', '-vv'),
                $command('scheduler:run', '--task=21', '-vvv'),
                $command('scheduler:run', '--unknown'),
            ]];
            yield 'errors' => [[
                ['COMMAND', 'an unexpected value', ['tokens' => ['scheduler:run', '--task=3'], 'sql' => ["UPDATE tx_scheduler_task SET parameters = '{\"way\":\"unexpected\"}' WHERE uid = 3"]] + $at],
                ['COMMAND', 'no message', ['tokens' => ['scheduler:run', '-f', '--task=3'], 'sql' => ["UPDATE tx_scheduler_task SET parameters = '{\"way\":\"silent\"}' WHERE uid = 3"]] + $at],
                $command('scheduler:list', '--group=1'),
                ['COMMAND', 'an error of PHP', ['tokens' => ['scheduler:run', '-f', '--task=3', '--task=1'], 'sql' => ["UPDATE tx_scheduler_task SET parameters = '{\"way\":\"error\"}' WHERE uid = 3"]] + $at],
                $command('scheduler:execute', '--task=3'),
                ['COMMAND', 'stopped by somebody else', ['tokens' => ['scheduler:run', '-f', '--task=4'], 'sql' => ["UPDATE tx_scheduler_task SET parameters = '{\"way\":\"stopped\"}' WHERE uid = 4"]] + $at],
            ]];
            yield 'broken tasks' => [[
                ['COMMAND', 'the first is not readable', ['tokens' => ['scheduler:run', '-vv'], 'sql' => ["UPDATE tx_scheduler_task SET nextexecution = 5, priority = 200 WHERE uid IN (51, 52)"]] + $at],
                $command('scheduler:run', '-vv'),
                $command('scheduler:list'),
            ]];
            yield 'executed tasks' => [[
                $command('scheduler:execute', '--task=1', '-t', '12'),
                $command('scheduler:execute', '--task=12', '-t', '1'),
                $command('scheduler:execute', '--task=g:1'),
                $command('scheduler:execute', '--task=g:2', '--task=g:0', '--ansi'),
                $command('scheduler:execute', '--task=g:3'),
                $command('scheduler:execute', '--task=g:9'),
                $command('scheduler:execute', '--task=999'),
                $command('scheduler:execute', '--task=21', '--task=21'),
                $command('scheduler:execute', '--task=22', '--task=6', '-n'),
            ]];
            yield 'no tasks' => [[
                ['COMMAND', 'nothing to execute', ['tokens' => ['scheduler:execute'], 'sql' => ['UPDATE tx_scheduler_task SET deleted = 1']] + $at],
                $command('scheduler:list'),
                $command('scheduler:run', '-vv'),
            ]];
            yield 'watched tasks' => [[$command('scheduler:list', '--watch', '--group=2')]];
            yield 'watched tasks in a terminal' => [[$command('scheduler:list', '-w5', '--group=2', '--ansi')]];
        }
    }
}
