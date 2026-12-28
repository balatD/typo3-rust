<?php

/*
 * Records symfony/console: parsed arguments and options, formatted messages, the blocks of
 * SymfonyStyle and tables.
 *
 * Usage: PHP_IMAGE=ghcr.io/typo3/core-testing-php82:1.15 Build/Scripts/rustOracle.sh console
 */

use Symfony\Component\Console\Formatter\OutputFormatter;
use Symfony\Component\Console\Helper\Table;
use Symfony\Component\Console\Helper\TableCell;
use Symfony\Component\Console\Helper\TableSeparator;
use Symfony\Component\Console\Input\ArgvInput;
use Symfony\Component\Console\Input\ArrayInput;
use Symfony\Component\Console\Input\InputArgument;
use Symfony\Component\Console\Input\InputDefinition;
use Symfony\Component\Console\Input\InputOption;
use Symfony\Component\Console\Output\BufferedOutput;
use Symfony\Component\Console\Output\OutputInterface;
use Symfony\Component\Console\Style\SymfonyStyle;

require dirname(__DIR__, 3) . '/vendor/autoload.php';

// Hexadecimal colors as they are
putenv('COLORTERM=truecolor');

$definitions = [
    'none' => [],
    'command' => [
        new InputArgument('command', InputArgument::REQUIRED),
        new InputArgument('site', InputArgument::OPTIONAL, '', 'main'),
        new InputOption('task', 'i', InputOption::VALUE_OPTIONAL | InputOption::VALUE_IS_ARRAY),
        new InputOption('force', 'f', InputOption::VALUE_NONE),
        new InputOption('stop', 's', InputOption::VALUE_NONE),
        new InputOption('days', 'd', InputOption::VALUE_REQUIRED, '', '14'),
        new InputOption('watch', 'w', InputOption::VALUE_OPTIONAL),
        new InputOption('verbose', 'v|vv|vvv', InputOption::VALUE_NONE),
        new InputOption('ansi', null, InputOption::VALUE_NEGATABLE),
    ],
    'only command' => [new InputArgument('command', InputArgument::REQUIRED)],
    'folders' => [
        new InputArgument('first', InputArgument::REQUIRED),
        new InputArgument('folders', InputArgument::REQUIRED | InputArgument::IS_ARRAY),
        new InputOption('list', 'l', InputOption::VALUE_REQUIRED | InputOption::VALUE_IS_ARRAY, '', ['a', 'b']),
        new InputOption('x', null, InputOption::VALUE_NONE),
    ],
];
$typed = [
    'none' => [[], ['a'], ['-x'], ['--x'], ['--'], ['--', 'a'], ['-'], ['']],
    'command' => [
        [], ['run'], ['run', 'a'], ['run', 'a', 'b'], ['run', '--task=13', '-f'], ['run', '--task', '13', '--task', '14'], ['run', '--task'], ['run', '--task='], ['run', '--task=', 'x'],
        ['run', '-i13'], ['run', '-i', '13'], ['run', '-i=13'], ['run', '-i', '-f'], ['run', '-fs'], ['run', '-fi13'], ['run', '-fsi'], ['run', '-fsi', '9'], ['run', '-fx'], ['run', '-x'], ['run', '-fä'], ['run', '-ä'],
        ['run', '--days'], ['run', '--days', '3'], ['run', '--days=3'], ['run', '--days', '-3'], ['run', '--days='], ['run', '--days', ''], ['run', '-d3'], ['run', '-d'], ['run', '--force=1'], ['run', '--force='], ['run', '--unknown'], ['run', '--unknown=1'],
        ['run', '--watch'], ['run', '--watch', '5'], ['run', '--watch', '--force'], ['run', '-w5'], ['run', '--no-ansi'], ['run', '--ansi'], ['run', '--no-ansi=1'], ['run', '--no-force'], ['run', '-v'], ['run', '-vv'], ['run', '-vvv'], ['run', '-vvvv'],
        ['run', '--', '--force'], ['--force', 'run'], ['--task', 'run'], ['run', ''], ['run', '', 'b'], ['run', '-'], ['run', '--task=1=2'], ['run', '--task=a b'], ['run', '--force', '--force'], ['run', '--days=1', '--days=2'], ['run', '--', '--', 'a'],
    ],
    'only command' => [['run', 'a'], ['run', '--a']],
    'folders' => [[], ['a'], ['a', 'b'], ['a', 'b', 'c', '--x', 'd'], ['a', '--list', 'c', 'b'], ['a', 'b', '--list'], ['a', 'b', '-lc', '-l', 'd'], ['a', 'b', '-l', '']],
];
$parameters = [
    'none' => [[], ['a' => 'b'], ['--a' => 1], ['-a' => 1], ['--' => 1, 'a' => 'b']],
    'only command' => [[], ['a' => 1]],
    'command' => [
        ['command' => 'run'], ['site' => 'a b'], ['site' => 0], ['command' => 'run', '--task' => [1, '2 3']], ['--task' => null], ['--task' => []], ['--task' => ['']], ['--task' => 5], ['--force' => null], ['--force' => true], ['--force' => false], ['--force' => 'x'],
        ['--days' => null], ['--days' => ''], ['--days' => 0], ['--days' => '0'], ['-d' => 4], ['-x' => 1], ['--watch' => null], ['--watch' => 2], ['--no-ansi' => null], ['--ansi' => null], ['--no-force' => 1], ['command' => 'run', '--days' => null], ['site' => "it's"], ['site' => 'a_b-c'], ['site' => ''], ['--watch' => 'a;b'], ['-i' => ['a', '$x']],
    ],
    'folders' => [['first' => 'a', 'folders' => ['1:/a b/', 'c']], ['folders' => []], ['first' => 'a'], ['--list' => ['x']]],
];
$inputs = [];
$describe = static function (callable $create): array {
    try {
        $input = $create();
        return ['arguments' => (object)$input->getArguments(), 'options' => (object)$input->getOptions()];
    } catch (Exception $exception) {
        return ['exception' => get_class($exception), 'message' => $exception->getMessage()];
    }
};
foreach ($typed as $name => $cases) {
    foreach ($cases as $tokens) {
        $definition = new InputDefinition($definitions[$name]);
        $inputs[] = ['definition' => $name, 'tokens' => $tokens] + $describe(static fn() => new ArgvInput(['bin', ...$tokens], $definition));
    }
}
foreach ($parameters as $name => $cases) {
    foreach ($cases as $case) {
        if ($name === 'command') {
            $case += ['command' => 'run'];
        }
        $definition = new InputDefinition($definitions[$name]);
        $inputs[] = ['definition' => $name, 'parameters' => (object)$case, 'text' => (string)new ArrayInput($case)] + $describe(static fn() => new ArrayInput($case, $definition));
    }
}

$long = 'The quick brown fox jumps over the lazy dog, and then it runs away from https://example.com/a/very/long/address/that/does/not/fit/into/one/line?because=it&is=long because the dog is awake.';
$messages = [
    '', '0', 'plain', '<info>info</info>', '<comment>a</comment> b <error>c</error>', '<fg=red>r</> n', '<fg=red;bg=blue;options=bold,underscore>x</>', '<options=bold>Group (id:1) </>', '<fg=yellow>a <fg=red>b</> c</>', '<unknown>x</unknown>', 'a < b > c', '\\<info>x\\</info>', '<info>open', 'x</info>', '<href=https://example.com>link</>', '<fg=#ff8700>hex</>',
    '<fg=nocolor>x</>', '<options=wrong>x</>', '<bg=default;fg=gray>x</>', '<INFO>x</INFO>', '<info>a</comment>', 'trailing \\', '<info>trailing \\</info>', '<foo=bar>x</foo>', '1<2 and 3>2', '<question>?</question>', "two\nlines", '<fg=black;bg=bright-white>x</>', '<a>', '</a>', 'Größe 日本', '<info></info>',
];
$formatted = [];
foreach ($messages as $message) {
    foreach ([false, true] as $decorated) {
        $formatter = new OutputFormatter($decorated);
        try {
            $formatted[] = ['message' => $message, 'decorated' => $decorated, 'result' => $formatter->format($message), 'escaped' => OutputFormatter::escape($message)];
        } catch (Exception $exception) {
            $formatted[] = ['message' => $message, 'decorated' => $decorated, 'exception' => get_class($exception), 'error' => $exception->getMessage()];
        }
    }
}

$steps = [
    [['success', 'Done.']], [['error', 'Failed.'], ['warning', 'Careful']], [['note', $long]], [['success', $long]], [['info', 'x'], ['comment', '<info>c</info>']], [['section', 'Scanning <info>folders</info>'], ['writeln', 'a'], ['success', 'b']], [['title', 'Größe']],
    [['writeln', 'a'], ['writeln', 'b'], ['note', 'c'], ['writeln', 'd']], [['write', 'a'], ['text', 'b'], ['listing', ['c', 'd']]], [['error', ["First\n", 'Second <b>', 'File: x']]], [['success', "a\r\nb\n\nc"]], [['error', 'backslash \\']], [['success', '日本語のとても長い名前がここにあります。もっと長い名前がここにあります。']],
    [['warning', str_repeat('x', 200)]], [['note', '']], [['text', 'a'], ['success', 'b']], [['newLine', 2], ['success', 'x']], [['error', 'a <info>not</info> a tag']], [['success', 'Exact ' . str_repeat('word ', 30)]],
];
$styles = [];
foreach ($steps as $calls) {
    foreach ([80, 40, 200] as $columns) {
        foreach ([false, true] as $decorated) {
            putenv('COLUMNS=' . $columns);
            $output = new BufferedOutput(OutputInterface::VERBOSITY_NORMAL, $decorated);
            $style = new SymfonyStyle(new ArrayInput([]), $output);
            foreach ($calls as [$method, $argument]) {
                $style->$method($argument);
            }
            $styles[] = ['calls' => $calls, 'columns' => $columns, 'decorated' => $decorated, 'result' => $output->fetch()];
        }
    }
}

$line = ['separator' => true];
$span = static fn(string $text, int $columns): array => ['text' => $text, 'colspan' => $columns];
$rule = ['colspan' => 5, 'separator' => true];
$scheduler = static fn(array ...$rows): array => ['headers' => ['ID', 'Task', 'Description', 'Frequency', 'Status'], 'maximum' => [1 => 50, 2 => 50, 4 => 50], 'rows' => $rows];
$group = static fn(string $label): array => [[$rule], [$span('<options=bold>' . $label . '</>', 5)], [$rule]];
$tables = [
    ['headers' => ['a', 'b'], 'rows' => [['1', '2'], ['longer', '3']]],
    ['headers' => ['a', 'b'], 'rows' => []],
    ['headers' => [], 'rows' => [['1', '2']]],
    ['headers' => ['uid', 'Größe'], 'rows' => [['1', '日本'], ['2', 'ä']]],
    ['headers' => ['a', 'b'], 'rows' => [['1', '2'], $line, ['3', '4']]],
    ['headers' => ['a', 'b', 'c'], 'rows' => [['1'], ['1', '2'], ['1', '2', '3']]],
    ['headers' => ['a', 'b'], 'rows' => [['one', "two\nlines"], ["x\ny\nz", '1']]],
    ['headers' => ['a', 'b'], 'rows' => [['<info>one', "<fg=red>two\nlines</>"], ['<error>bad</error>', '<']]],
    ['headers' => ['a', 'b'], 'maximum' => [1 => 10], 'rows' => [['one', 'a text that is much longer than ten'], ['two', 'averyveryverylongword'], ['three', '<fg=green>a colored text that wraps</>']]],
    ['headers' => ['a', 'b'], 'rows' => [[$span('both of them with a long text', 2)], ['1', '2']]],
    ['headers' => ['a', 'b', 'c'], 'rows' => [[$span('two', 2), 'x'], ['1', '2', '3'], ['1', $span('two', 2)]]],
    $scheduler(),
    $scheduler(...$group('No task group defined (id:0) ')),
    $scheduler(...$group('No task group defined (id:0) '), ...[['1', 'Caching garbage collection (caching)', '', '', '<fg=green>Enabled</>']]),
    $scheduler(...$group('Group A (id:1) <fg=yellow>disabled</>'), ...[['12', 'Table garbage collection (scheduler) (sys_log, 180 days and more text)', 'A description that is so long that it needs several lines in the column of the table', '0 */2 * * mon-fri', '<fg=red>Failure (Exception: something is wrong with this task and it says so at length)</>, <fg=blue>Running</>']], ...$group('Second (id:2) '), ...[['3', 'x', "multi\nline", '3600', '']]),
    $scheduler(...$group(str_repeat('A long group name ', 14))),
    ['headers' => ['a'], 'rows' => [['back\\'], ['\\<info>']]],
];
$rendered = [];
foreach ($tables as $case) {
    foreach ([false, true] as $decorated) {
        $output = new BufferedOutput(OutputInterface::VERBOSITY_NORMAL, $decorated);
        $table = new Table($output);
        $table->setHeaders($case['headers']);
        foreach ($case['maximum'] ?? [] as $column => $width) {
            $table->setColumnMaxWidth($column, $width);
        }
        $cell = static fn(array|string $cell): TableCell|string => match (true) {
            is_string($cell) => $cell,
            isset($cell['separator']) => new TableSeparator(['colspan' => $cell['colspan']]),
            default => new TableCell($cell['text'], ['colspan' => $cell['colspan']]),
        };
        $table->setRows(array_map(static fn(array $row) => $row === $line ? new TableSeparator() : array_map($cell, $row), $case['rows']));
        $table->render();
        $first = $output->fetch();
        // `scheduler:list --watch` renders again
        $table->render();
        $rendered[] = $case + ['decorated' => $decorated, 'result' => $first, 'again' => $output->fetch()];
    }
}

$synopses = array_map(static fn(array $definition): string => (new InputDefinition($definition))->getSynopsis(), $definitions);

file_put_contents($argv[1], json_encode(['synopses' => $synopses, 'inputs' => $inputs, 'formatted' => $formatted, 'styles' => $styles, 'tables' => $rendered], JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR) . "\n");
