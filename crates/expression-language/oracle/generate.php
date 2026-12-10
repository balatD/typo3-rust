<?php

/*
 * Evaluates expressions with the upstream symfony/expression-language and records
 * results, warnings and exceptions as the expected output of the Rust port.
 *
 * Every case is either evaluated against the variables and functions of
 * environment.php, or parsed with unknown names allowed and dumped.
 *
 * Usage: Build/Scripts/rustOracle.sh expression-language
 */

use Symfony\Component\ExpressionLanguage\ExpressionFunction;
use Symfony\Component\ExpressionLanguage\ExpressionFunctionProviderInterface;
use Symfony\Component\ExpressionLanguage\ExpressionLanguage;
use Symfony\Component\ExpressionLanguage\Parser;
use TYPO3\CMS\Core\TypoScript\Tokenizer\Line\ConditionLine;
use TYPO3\CMS\Core\TypoScript\Tokenizer\LossyTokenizer;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';
require __DIR__ . '/environment.php';

$cases = [];
$add = static function (string $name, string $expression, string $mode) use (&$cases): void {
    $cases[$mode . "\0" . $expression] ??= ['name' => $name, 'mode' => $mode, 'expression' => $expression];
};

foreach (require __DIR__ . '/cases.php' as $group => $expressions) {
    foreach ($expressions as $expression) {
        $label = strlen($expression) > 80 ? substr($expression, 0, 40) . '…(' . strlen($expression) . ' bytes)' : $expression;
        $add($group . ': ' . $label, $expression, 'evaluate');
        $add($group . ': ' . $label, $expression, 'dump');
    }
}

$all = ['null', 'true', 'false', '0', '1', '-1', '7', '0.0', '1.5', '-1.5', '"0"', '"1"', '""', '"abc"', '"1abc"', '" 1"', '"1 "', '"1.0"', '"1e1"', '"10"', '"9"', '[]', '[1]', '[1, 2]', '{a: 1}', 'obj', 'plain', 'nan', 'inf', 'big', 'small'];
$matrix = [
    'comparison' => [
        ['==', '===', '!=', '!==', '<', '>', '<=', '>='],
        ['null', 'true', 'false', '0', '1', '-1', '1.5', '"0"', '"1"', '""', '"abc"', '"1abc"', '" 1"', '"1.0"', '"10"', '"9"', '[]', '[1]', '{a: 1}', 'obj', 'nan', 'inf'],
    ],
    'arithmetic' => [
        ['+', '-', '*', '/', '%', '**'],
        ['null', 'true', 'false', '0', '1', '-1', '7', '1.5', '-1.5', '"0"', '"1"', '""', '"abc"', '"1abc"', '" 1"', '"1.5"', '[1]', 'obj', 'big', 'nan'],
    ],
    'bitwise' => [
        ['|', '&', '^', '<<', '>>'],
        ['null', 'true', '0', '1', '-1', '7', '1.5', '"1"', '"abc"', '"5"', '""', '[1]', 'obj', 'big'],
    ],
    'concat' => [
        ['~'],
        ['null', 'true', 'false', '0', '-1', '1.5', '-0.0', '"abc"', '""', '[]', '[1]', 'obj', 'plain', 'nan', 'inf', 'big'],
    ],
    'logic' => [
        ['and', 'or', 'xor', '&&', '||'],
        ['null', 'true', 'false', '0', '1', '"0"', '""', '[]', '[0]', 'obj'],
    ],
    'string' => [
        ['contains', 'starts with', 'ends with'],
        ['null', 'true', '0', '1', '1.5', '"1"', '"abc"', '""', '[1]', 'obj', 'plain'],
    ],
    'range' => [
        ['..'],
        ['null', 'true', 'false', '0', '1', '-1', '1.5', '"0"', '"1"', '""', '"a"', '"abc"', '"5"', '[1]', 'nan'],
    ],
];
foreach ($matrix as $group => [$operators, $operands]) {
    foreach ($operators as $operator) {
        foreach ($operands as $left) {
            foreach ($operands as $right) {
                $add("matrix $group: ($left) $operator ($right)", "($left) $operator ($right)", 'evaluate');
            }
        }
    }
}
foreach (['in', 'not in'] as $operator) {
    foreach (['null', 'true', '0', '1', '"1"', '1.0', '"a"', '[1]', 'obj'] as $left) {
        foreach (['[1, 2]', '["1"]', '[true]', '[null]', '[[1]]', '[obj]', '"abc"', 'null', 'obj'] as $right) {
            $add("matrix in: ($left) $operator ($right)", "($left) $operator ($right)", 'evaluate');
        }
    }
}
foreach (['null', 'true', '1', '1.5', '"abc"', '[1]', 'obj'] as $left) {
    foreach (['"/a/"', '"/1/"', 'null', '1', '"abc"', '[1]', 'obj'] as $right) {
        $add("matrix matches: ($left) matches ($right)", "($left) matches ($right)", 'evaluate');
    }
}
foreach (['not', '!', '-', '+', '~'] as $operator) {
    foreach ($all as $operand) {
        $add("matrix unary: $operator ($operand)", "$operator ($operand)", 'evaluate');
    }
}

// Conditions from TypoScript and TSconfig in the repository, including test fixtures.
$sources = [];
$files = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($root . '/typo3/sysext', FilesystemIterator::SKIP_DOTS));
foreach ($files as $file) {
    $path = $file->getPathname();
    if (preg_match('/\.(typoscript|tsconfig)$/', $path)) {
        $sources[$path][] = file_get_contents($path);
    } elseif (str_contains($path, '/Tests/') && str_ends_with($path, '.csv')) {
        $handle = fopen($path, 'r');
        while (($row = fgetcsv($handle, null, ',', '"', '\\')) !== false) {
            foreach ($row as $cell) {
                if (is_string($cell) && str_contains($cell, "\n")) {
                    $sources[$path][] = $cell;
                }
            }
        }
        fclose($handle);
    } elseif (preg_match('#/Tests/.*/TypoScript/.*\.php$#', $path)) {
        $tokens = token_get_all(file_get_contents($path));
        foreach ($tokens as $i => $token) {
            if (is_array($token) && $token[0] === T_CONSTANT_ENCAPSED_STRING) {
                $sources[$path][] = eval('return ' . $token[1] . ';');
            } elseif (is_array($token) && $token[0] === T_ENCAPSED_AND_WHITESPACE
                && ($tokens[$i - 1][0] ?? null) === T_START_HEREDOC && ($tokens[$i + 1][0] ?? null) === T_END_HEREDOC
            ) {
                $sources[$path][] = str_contains($tokens[$i - 1][1], "'") ? $token[1] : stripcslashes($token[1]);
            }
        }
    }
}
ksort($sources);
$tokenizer = new LossyTokenizer();
foreach ($sources as $path => $strings) {
    foreach ($strings as $source) {
        if (!preg_match('/^[ \t]*\[/m', $source)) {
            continue;
        }
        foreach ($tokenizer->tokenize($source)->getNextLine() as $line) {
            if ($line instanceof ConditionLine) {
                $expression = $line->getTokenValue()->getValue();
                $name = 'repository ' . substr($path, strlen($root) + 1) . ': ' . $expression;
                $add($name, $expression, 'evaluate');
                $add($name, $expression, 'dump');
            }
        }
    }
}

$provider = new class () implements ExpressionFunctionProviderInterface {
    public function getFunctions(): array
    {
        $functions = [];
        foreach (oracleFunctions() as $name => $evaluator) {
            $functions[] = new ExpressionFunction($name, static fn (): string => '', $evaluator);
        }
        return $functions;
    }
};
$expressionLanguage = new ExpressionLanguage(null, [$provider]);
$values = oracleValues();

$encodeString = static fn (string $value): array => mb_check_encoding($value, 'UTF-8') ? ['string', $value] : ['bytes', bin2hex($value)];
$encode = static function (mixed $value) use (&$encode, $encodeString): array {
    return match (true) {
        $value === null => ['null'],
        is_bool($value) => ['bool', $value],
        is_int($value) => ['int', $value],
        is_float($value) => ['float', var_export($value, true)],
        is_string($value) => $encodeString($value),
        is_array($value) => ['array', array_map(
            static fn ($key) => [is_int($key) ? $key : $encodeString($key)[1], $encode($value[$key])],
            array_keys($value)
        )],
        is_object($value) => ['object', get_class($value), property_exists($value, 'name') ? $value->name : null],
    };
};
// Error messages of userland TypeErrors name the calling file, which differs between PHP and Rust.
$message = static function (Throwable $e): string {
    $message = preg_replace('/,? called in \S+ on line \d+/', '', $e->getMessage());
    $message = preg_replace('/ in \/\S+ on line \d+/', '', $message);
    if (!mb_check_encoding($message, 'UTF-8')) {
        mb_substitute_character(0xFFFD);
        $message = mb_convert_encoding($message, 'UTF-8', 'UTF-8');
    }
    return $message;
};
$levels = [E_WARNING => 'Warning', E_NOTICE => 'Notice', E_DEPRECATED => 'Deprecated', E_USER_WARNING => 'Warning', E_USER_NOTICE => 'Notice', E_USER_DEPRECATED => 'Deprecated'];

$lines = [];
foreach ($cases as $case) {
    $warnings = [];
    set_error_handler(static function (int $level, string $message) use (&$warnings, $levels): bool {
        $warnings[] = ($levels[$level] ?? 'Error') . ': ' . $message;
        return true;
    });
    try {
        if ($case['mode'] === 'evaluate') {
            $case['result'] = $encode($expressionLanguage->evaluate($case['expression'], $values));
        } else {
            $flags = Parser::IGNORE_UNKNOWN_VARIABLES | Parser::IGNORE_UNKNOWN_FUNCTIONS;
            $case['result'] = $encodeString($expressionLanguage->parse($case['expression'], [], $flags)->getNodes()->dump());
        }
    } catch (Throwable $e) {
        $case['error'] = [get_class($e), $message($e)];
    } finally {
        restore_error_handler();
    }
    if ($warnings) {
        $case['warnings'] = $warnings;
    }
    $lines[] = json_encode($case, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR, 4096);
}

file_put_contents($argv[1], "[\n" . implode(",\n", $lines) . "\n]\n");
fwrite(STDERR, sprintf("%d cases written\n", count($lines)));
