<?php

/*
 * Records cron expressions and the times of tasks: the data of the unit tests of EXT:scheduler, more
 * expressions, and time zones with clock changes.
 *
 * Usage: Build/Scripts/rustOracle.sh scheduler
 */

use TYPO3\CMS\Scheduler\CronCommand\CronCommand;
use TYPO3\CMS\Scheduler\CronCommand\NormalizeCommand;
use TYPO3\CMS\Scheduler\Execution;
use TYPO3\CMS\Scheduler\Tests\Unit\CronCommand\CronCommandTest;
use TYPO3\CMS\Scheduler\Tests\Unit\CronCommand\NormalizeCommandTest;
use TYPO3\CMS\Scheduler\Tests\Unit\ExecutionTest;

$loader = require dirname(__DIR__, 3) . '/vendor/autoload.php';
$loader->addPsr4('TYPO3\\CMS\\Scheduler\\Tests\\', dirname(__DIR__, 3) . '/typo3/sysext/scheduler/Tests/');
date_default_timezone_set('UTC');

$result = static function (callable $callback): array {
    try {
        return ['result' => $callback()];
    } catch (Throwable $exception) {
        return ['exception' => get_class($exception), 'code' => $exception->getCode(), 'message' => $exception->getMessage()];
    }
};

// Every expression of a data provider, alone and in each of the five fields
$expressions = [];
foreach ((new ReflectionClass(NormalizeCommandTest::class))->getMethods(ReflectionMethod::IS_STATIC) as $method) {
    if (!str_ends_with($method->getName(), 'DataProvider')) {
        continue;
    }
    foreach ($method->invoke(null) as $case) {
        if (is_string($case[0] ?? null) || is_int($case[0] ?? null)) {
            $expressions[] = (string)$case[0];
        }
    }
}
array_push(
    $expressions,
    '*/0', '*/-2', '*/2/3', '1-5/2', '5/2', '1-3-5', '5-1', '00', '01', '07', '08', '0a', '0', '7', '8', '59', '60', '-1', '1.5', '3x', '9x', '1,1,2', ',', '1,', '', ' ', '*,1', '1-', '-', '*-2', '1/', '/', '/2', '*/x', '1-3/x',
    'jan', 'JAN', 'January', 'sept', 'sep', 'mar', 'mars', 'dec-jan', 'jan-mar', 'jan-dec/3', 'feb/2', 'x', 'may', 'jun,jul', '12', '13', '001', '1,feb', 'mon', 'Monday', 'tues', 'tue-thu', 'sun', 'sat,sun', 'sun-tue', 'thur', 'wednes', '6-7', '0-3', '1-0', '7,0',
);
$commands = ['* * * *', '* * * * * *', '', '*  * * * *', ' * * * * * ', '@yearly', '@annually', '@monthly', '@weekly', '@daily', '@midnight', '@hourly', '@reboot', '@Daily', "* * * * *\n", '3600', '30 4 1,15 * 5'];
foreach (array_unique($expressions) as $expression) {
    $commands[] = $expression;
    for ($field = 0; $field < 5; $field++) {
        $fields = array_fill(0, 5, '*');
        $fields[$field] = $expression;
        $commands[] = implode(' ', $fields);
    }
}
$normalized = array_map(static fn(string $command): array => ['command' => $command] + $result(static fn(): string => NormalizeCommand::normalize($command)), array_values(array_unique($commands)));

$next = [];
$add = static function (string $zone, string $command, int $start) use (&$next, $result): void {
    date_default_timezone_set($zone);
    $times = [];
    for ($i = 0, $time = $start; $i < 4; $i++) {
        $one = $result(static function () use ($command, $time): int {
            $instance = new CronCommand($command, $time);
            $instance->calculateNextValue();
            return $instance->getTimestamp();
        });
        $times[] = $one;
        if (!isset($one['result'])) {
            break;
        }
        $time = $one['result'];
    }
    $next[] = ['zone' => $zone, 'command' => $command, 'start' => $start, 'times' => $times];
    date_default_timezone_set('UTC');
};
foreach (['expectedTimestampDataProvider', 'expectedCalculatedTimestampDataProvider'] as $provider) {
    foreach (CronCommandTest::$provider() as $case) {
        $add('UTC', $case[0], $case[1]);
    }
}
$add('Europe/Berlin', '* 3 28 mar *', 1262304000);
$add('UTC', '* * 31 apr *', 1262304000);
$changes = [
    // Clocks go forward and back, at midnight, by half an hour, and never
    'Europe/Berlin' => ['2026-03-28 12:00', '2026-03-29 00:30', '2026-10-24 12:00', '2026-10-25 01:30', '2026-10-25 02:30'],
    'America/New_York' => ['2026-03-07 12:00', '2026-10-31 12:00', '2026-11-01 00:59'],
    'America/Santiago' => ['2026-04-04 12:00', '2026-09-05 12:00'],
    'Australia/Lord_Howe' => ['2026-04-04 12:00', '2026-10-03 12:00'],
    'Asia/Kolkata' => ['2026-03-28 12:00'],
];
foreach ($changes as $zone => $starts) {
    foreach ($starts as $start) {
        $start = (new DateTimeImmutable($start, new DateTimeZone($zone)))->getTimestamp();
        foreach (['* * * * *', '*/15 2 * * *', '30 2 * * *', '0 3 * * *', '0 0 * * *', '15 0,1,2,3 * * *', '0 * * * *', '30 1 * * sun', '0 2 29 * *', '59 23 * * *'] as $command) {
            $add($zone, $command, $start + 17);
        }
    }
}

$executions = [];
$execute = static function (string $zone, Execution $execution, int $now) use (&$executions, $result): void {
    date_default_timezone_set($zone);
    $executions[] = ['zone' => $zone, 'details' => $execution->toArray(), 'now' => $now] + $result(static fn(): int => $execution->calculateNextIntervalExecution($now));
    date_default_timezone_set('UTC');
};
foreach (ExecutionTest::nextIntervalExecutionKeepsLocalWallClockTimeDataProvider() as [$zone, $start, $interval, $now]) {
    $zoned = static fn(string $time): int => (new DateTimeImmutable($time, new DateTimeZone($zone)))->getTimestamp();
    $execute($zone, Execution::createRecurringExecution($zoned($start), $interval), $zoned($now));
}
foreach ($changes as $zone => $starts) {
    foreach ($starts as $now) {
        $now = (new DateTimeImmutable($now, new DateTimeZone($zone)))->getTimestamp();
        foreach (['00:00', '00:15', '01:59', '02:00', '02:30', '03:00', '23:59'] as $time) {
            $start = (new DateTimeImmutable('2026-01-05 ' . $time, new DateTimeZone($zone)))->getTimestamp();
            foreach ([60, 3600, 86400, 3 * 86400, 90000] as $interval) {
                $execute($zone, Execution::createRecurringExecution($start, $interval), $now);
                $execute($zone, Execution::createRecurringExecution($start, $interval), $now + 86400);
            }
        }
    }
}

// `getNextExecution()` asks for the time itself: starts and ends relative to it, far enough from a minute
$relative = [];
foreach ([
    ['single', Execution::createSingleExecution(...), [-100, 100]],
    ['details', null, [
        ['start' => -100], ['start' => 100], ['start' => -100, 'end' => -50], ['start' => 100, 'end' => -50], ['start' => -100, 'interval' => 1000], ['start' => -100, 'interval' => 1000, 'end' => 100], ['start' => -100, 'interval' => 1000, 'end' => 2000],
        ['start' => -5000, 'interval' => 86400 * 2], ['start' => -100, 'cronCmd' => 'wrong'], ['start' => 100, 'cronCmd' => 'wrong'], ['start' => -100, 'cronCmd' => '0'], ['start' => -100, 'isNewSingleExecution' => true, 'end' => -50],
    ]],
] as [$kind, , $cases]) {
    foreach ($cases as $case) {
        $now = time();
        $details = is_array($case) ? $case : ['start' => $case, 'isNewSingleExecution' => true];
        foreach (['start', 'end'] as $key) {
            if (isset($details[$key])) {
                $details[$key] += $now;
            }
        }
        $execution = Execution::createFromDetails($details);
        $times = [];
        for ($i = 0; $i < 2; $i++) {
            $one = $result(static fn(): int => $execution->getNextExecution());
            if (isset($one['result'])) {
                $one['result'] -= $now;
            }
            $times[] = $one;
        }
        if (time() !== $now) {
            throw new RuntimeException('The second has changed, once more');
        }
        $relative[] = ['details' => is_array($case) ? $case : ['start' => $case, 'isNewSingleExecution' => true], 'times' => $times, 'recurring' => $execution->isRecurring()];
    }
}
$details = [];
foreach ([[], ['start' => '12', 'end' => null, 'interval' => '3x', 'multiple' => 'x', 'cronCmd' => 5, 'isNewSingleExecution' => '0', 'other' => 1], ['cronCmd' => null, 'multiple' => 0]] as $case) {
    $details[] = ['details' => (object)$case, 'result' => Execution::createFromDetails($case)->toArray()];
}

file_put_contents($argv[1], json_encode(['normalized' => $normalized, 'next' => $next, 'executions' => $executions, 'relative' => $relative, 'details' => $details], JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR) . "\n");
