<?php

/*
 * Renders the oracle corpus with the upstream typo3fluid/fluid TemplateView and records the
 * output (or exception class, code and message) and PHP warnings of each case as the
 * expected output of the Rust port.
 *
 * Cases: hand-written ones from cases.php, matrices of ViewHelpers, escaping contexts and
 * expressions over the variables of environment.php, and every template of the repository
 * (rendered with TYPO3's ViewHelpers replaced by a stub).
 *
 * Usage: Build/Scripts/rustOracle.sh fluid
 */

use TYPO3Fluid\Fluid\Core\ErrorHandler\TolerantErrorHandler;
use TYPO3Fluid\Fluid\Core\Rendering\RenderingContext;
use TYPO3Fluid\Fluid\Core\ViewHelper\LenientArgumentProcessor;
use TYPO3Fluid\Fluid\View\TemplateView;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';
require __DIR__ . '/environment.php';
require __DIR__ . '/ViewHelpers.php';

$cases = [];
$add = static function (string $group, array $case) use (&$cases): void {
    $key = $group . "\0" . json_encode($case);
    $cases[$key] ??= ['group' => $group] + $case;
};

foreach (require __DIR__ . '/cases.php' as $group => $groupCases) {
    foreach ($groupCases as $case) {
        $add($group, is_string($case) ? ['source' => $case] : $case);
    }
}

$variables = array_merge(array_keys(oracleVariables()), ['undefined']);

// Value ViewHelpers applied to every variable, inline and as tag.
$valueViewHelpers = [
    'format.case' => ['value', ''], 'format.case lower' => ['value', 'mode: \'lower\''],
    'format.case capitalWords' => ['value', 'mode: \'capitalWords\''], 'format.trim' => ['value', ''],
    'format.raw' => ['value', ''], 'format.htmlspecialchars' => ['value', ''], 'format.nl2br' => ['value', ''],
    'format.number' => [null, ''], 'format.urlencode' => ['value', ''], 'format.stripTags' => ['value', ''],
    'format.json' => ['value', ''], 'format.cdata' => ['value', ''], 'format.printf' => ['value', 'arguments: {0: 1}'],
    'count' => ['subject', ''], 'first' => ['value', ''], 'last' => ['value', ''],
    'join' => ['value', 'separator: \', \''], 'split' => ['value', 'separator: \' \''], 'length' => ['value', ''],
    'max' => ['value', ''], 'min' => ['value', ''], 'flatten' => ['value', ''], 'floor' => ['value', ''],
    'ceil' => ['value', ''], 'round' => ['value', ''], 'or' => ['content', 'alternative: \'alt\''],
    'spaceless' => [null, ''], 'debug' => [null, ''], 'debug html' => [null, 'html: 1'],
    'replace' => ['value', 'search: \'e\', replace: \'E\''], 'merge' => ['array', 'with: {x: 1}'],
    'variable' => ['value', 'name: \'v\''], 'inline' => ['code', ''], 'constant' => ['name', ''],
];
foreach ($valueViewHelpers as $label => [$argument, $extra]) {
    $name = explode(' ', $label)[0];
    foreach ($variables as $variable) {
        if (in_array($variable, ['iterator', 'safe', 'bag'], true) && str_starts_with($name, 'debug')) {
            continue;
        }
        $add('matrix viewhelpers', ['source' => '{' . $variable . ' -> f:' . $name . '(' . $extra . ')}']);
        if ($argument !== null) {
            $attributes = $extra === '' ? '' : ' ' . preg_replace(['/(\w+): /', '/\'([^\']*)\'/', '/(\{[^}]*\})/'], ['$1=', '"$1"', '"$1"'], str_replace(', ', ' ', $extra));
            $add('matrix viewhelpers', ['source' => '<f:' . $name . ' ' . $argument . '="{' . $variable . '}"' . $attributes . ' />']);
        }
    }
}

// Structural ViewHelpers fed with every variable.
foreach ($variables as $variable) {
    foreach ([
        '<f:if condition="{%s}">then<f:else>else</f:else></f:if>',
        '<f:for each="{%s}" as="x" key="k">[{k}:{x}]</f:for>',
        '<f:for each="{%s}" as="x" iteration="i">{i.cycle}/{i.total}</f:for>',
        '<f:for each="{list}" as="x"><f:cycle values="{%s}" as="c">[{c}]</f:cycle></f:for>',
        '<f:alias map="{%s}">{text}</f:alias>',
        '<f:render section="S" arguments="{%s}" /><f:section name="S">[{text}]</f:section>',
        '<f:contains value="a" subject="{%s}">in<f:else>out</f:else></f:contains>',
        '<f:startsWith subject="{%s}" search="H">yes<f:else>no</f:else></f:startsWith>',
        '<f:switch expression="{%s}"><f:case value="Hello World">hello</f:case><f:case value="42">answer</f:case><f:defaultCase>other</f:defaultCase></f:switch>',
        '<f:groupedFor each="{%s}" as="g" groupBy="category">{groupKey}</f:groupedFor>',
        '<f:range start="{%s}" end="3" />',
        '<f:format.number decimals="{%s}">1234.5678</f:format.number>',
        '{f:format.case(value: \'x\', mode: %s)}',
        '<f:format.trim characters="{%s}">  Hello World  </f:format.trim>',
        '<f:render partial="{%s}" optional="1" />',
        '<f:debug typeOnly="1">{%s}</f:debug>',
    ] as $template) {
        if ($variable === 'big' && (str_contains($template, 'decimals') || str_contains($template, 'range'))) {
            continue;
        }
        $add('matrix structure', ['source' => sprintf($template, $variable)]);
    }
}

// Escaping contexts for every variable.
foreach ($variables as $variable) {
    foreach ([
        '{%s}',
        'prefix {%s} suffix',
        '<f:format.raw>{%s}</f:format.raw>',
        '<f:if condition="1">{%s}</f:if>',
        '<f:if condition="1" then="{%s}" />',
        '{f:if(condition: 1, then: %s)}',
        '{f:if(condition: 1, then: \'{%s}\')}',
        '<f:variable name="x" value="{%s}" />{x}',
        '<f:alias map="{x: %s}">{x}</f:alias>',
        '<f:for each="{0: 1}" as="y">{%s}</f:for>',
        '<f:format.htmlspecialchars>{%s}</f:format.htmlspecialchars>',
        '{%s -> f:format.raw()}{%s}',
        '<![CDATA[{{{%s}}}]]>',
    ] as $template) {
        $add('matrix escaping', ['source' => str_replace('%s', $variable, $template)]);
    }
}

// Boolean expressions.
$operands = ['{number}', '{numericString}', '{text}', '{empty}', '{zero}', '{nothing}', '{yes}', '{no}', '{list}', '{float}', '\'42\'', '42', '0', '\'abc\'', '1.5', 'true', '{user}', '{safe}', '{bag}'];
$operators = ['==', '!=', '===', '!==', '<', '<=', '>', '>=', '%', '&&', '||'];
foreach ($operands as $left) {
    $add('matrix boolean', ['source' => '<f:if condition="' . $left . '">T<f:else>F</f:else></f:if>']);
    $add('matrix boolean', ['source' => '<f:if condition="!' . $left . '">T<f:else>F</f:else></f:if>']);
    foreach ($operators as $operator) {
        foreach ($operands as $right) {
            $add('matrix boolean', ['source' => '<f:if condition="' . $left . ' ' . $operator . ' ' . $right . '">T<f:else>F</f:else></f:if>']);
        }
    }
}

// Math expressions.
$mathOperands = ['number', 'float', 'zero', 'negative', 'numericString', 'floatString', 'text', 'nothing', 'yes', 'list', '3', '2.5', '0', 'big'];
foreach (['+', '-', '*', '/', '%', '^'] as $operator) {
    foreach ($mathOperands as $left) {
        foreach ($mathOperands as $right) {
            $add('matrix math', ['source' => '{' . $left . ' ' . $operator . ' ' . $right . '}']);
        }
    }
}

// Casts and ternaries.
foreach ($variables as $variable) {
    foreach (['integer', 'boolean', 'string', 'float', 'array'] as $type) {
        $add('matrix casting', ['source' => '{' . $variable . ' as ' . $type . '}']);
    }
    $add('matrix ternary', ['source' => '{' . $variable . ' ? \'yes\' : \'no\'}']);
    $add('matrix ternary', ['source' => '{' . $variable . ' ?: \'fallback\'}']);
    $add('matrix ternary', ['source' => '{yes ? ' . $variable . ' : \'no\'}']);
    $add('matrix ternary', ['source' => '{!' . $variable . ' ? \'a\' : \'b\'}']);
}

// Every template of the repository, with the paths of its extension.
$repositoryFiles = [];
$files = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($root . '/typo3/sysext', FilesystemIterator::SKIP_DOTS));
foreach ($files as $fileInfo) {
    $path = $fileInfo->getPathname();
    if (str_ends_with($path, '.html') && (str_contains($path, '/Resources/Private/') || str_contains($path, '/Tests/'))) {
        $repositoryFiles[] = substr($path, strlen($root) + 1);
    }
}
sort($repositoryFiles);
foreach ($repositoryFiles as $path) {
    $add('repository', ['repository' => $path]);
}

$constants = [];
foreach ($repositoryFiles as $path) {
    preg_match_all('/f:constant\\(name:\\s*\'([^\']+)\'|<f:constant name="([^"]+)"/', file_get_contents($root . '/' . $path), $found, PREG_SET_ORDER);
    foreach ($found as $match) {
        $name = $match[2] ?? '' ?: $match[1];
        $name = str_replace('\\\\', '\\', $name);
        if (defined($name)) {
            $value = constant($name);
            $constants[$name] = is_object($value) ? ['object', get_class($value)] : $value;
        }
    }
}
ksort($constants);

$stubClasses = oracleStubClasses($root);
foreach ($stubClasses as $class) {
    class_exists($class);
}
foreach (glob($root . '/vendor/typo3fluid/fluid/src/ViewHelpers/{,*/}*ViewHelper.php', GLOB_BRACE) as $file) {
    class_exists('TYPO3Fluid\\Fluid\\ViewHelpers\\' . str_replace(['/', '.php'], ['\\', ''], substr($file, strlen($root . '/vendor/typo3fluid/fluid/src/ViewHelpers/'))));
}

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
        is_object($value) => ['object', get_class($value)],
    };
};
$normalize = static function (string $text) use ($root): string {
    $text = str_replace($root, '{root}', $text);
    $text = preg_replace('/template_([A-Za-z0-9_]*)_[0-9a-f]{16}/', 'template_$1_{hash}', $text);
    $text = preg_replace('/,? called in \S+ on line \d+/', '', $text);
    $text = preg_replace('/ in \/\S+ on line \d+/', '', $text);
    if (!mb_check_encoding($text, 'UTF-8')) {
        mb_substitute_character(0xFFFD);
        $text = mb_convert_encoding($text, 'UTF-8', 'UTF-8');
    }
    return $text;
};
$normalizeStrings = static function (array $encoded) use (&$normalizeStrings, $normalize): array {
    if ($encoded[0] === 'string') {
        return ['string', $normalize($encoded[1])];
    }
    if ($encoded[0] === 'array') {
        return ['array', array_map(static fn ($entry) => [$entry[0], $normalizeStrings($entry[1])], $encoded[1])];
    }
    return $encoded;
};
$levels = [E_WARNING => 'Warning', E_NOTICE => 'Notice', E_DEPRECATED => 'Deprecated', E_USER_WARNING => 'Warning', E_USER_NOTICE => 'Notice', E_USER_DEPRECATED => 'Deprecated'];

$render = static function (array $case) use ($root): mixed {
    $context = new RenderingContext();
    $resolver = new OracleViewHelperResolver();
    $resolver->addNamespace('my', OracleComponents::class);
    $resolver->addNamespace('open', OracleOpenComponents::class);
    $resolver->addNamespace('test', 'OracleTest');
    $context->setViewHelperResolver($resolver);
    $context->setControllerName('Default');
    $context->setControllerAction('Default');
    if (($case['errorHandler'] ?? null) === 'tolerant') {
        $context->setErrorHandler(new TolerantErrorHandler());
    }
    if (($case['processor'] ?? null) === 'lenient') {
        $context->setArgumentProcessor(new LenientArgumentProcessor());
    }
    $paths = $context->getTemplatePaths();
    $absolute = static fn (array $list): array => array_map(static fn ($path) => __DIR__ . '/' . $path, $list);
    [$templates, $partials, $layouts] = $case['paths'] ?? [['Fixtures/Templates/'], ['Fixtures/Partials/'], ['Fixtures/Layouts/']];
    $action = null;
    if (isset($case['repository'])) {
        $resolver->addNamespace('f', 'TYPO3\\CMS\\Fluid\\ViewHelpers');
        $resolver->addNamespace('core', 'TYPO3\\CMS\\Core\\ViewHelpers');
        $resolver->addNamespace('formvh', 'TYPO3\\CMS\\Form\\ViewHelpers');
        $position = strrpos($case['repository'], '/Resources/Private/');
        $private = substr($case['repository'], 0, $position === false ? strpos($case['repository'], '/Tests/') : $position) . '/Resources/Private/';
        $shared = [$root . '/typo3/sysext/core/Resources/Private/', $root . '/typo3/sysext/backend/Resources/Private/', $root . '/' . $private];
        $paths->setPartialRootPaths(array_map(static fn ($path) => $path . 'Partials/', $shared));
        $paths->setLayoutRootPaths(array_map(static fn ($path) => $path . 'Layouts/', $shared));
        $paths->setTemplatePathAndFilename($root . '/' . $case['repository']);
    } else {
        $paths->setTemplateRootPaths($absolute($templates));
        $paths->setPartialRootPaths($absolute($partials));
        $paths->setLayoutRootPaths($absolute($layouts));
        if (isset($case['format'])) {
            $paths->setFormat($case['format']);
        }
        if (isset($case['source'])) {
            $paths->setTemplateSource($case['source']);
        } elseif (isset($case['templateFile'])) {
            $paths->setTemplatePathAndFilename(__DIR__ . '/' . $case['templateFile']);
        } else {
            [$controller, $action] = $case['file'];
            $context->setControllerName($controller);
        }
    }
    $view = new TemplateView($context);
    $view->assignMultiple(oracleVariables());
    $renders = $case['renders'] ?? 1;
    if ($renders === 1) {
        return $view->render($action);
    }
    $outputs = [];
    for ($i = 0; $i < $renders; $i++) {
        $outputs[] = $view->render($action);
    }
    return $outputs;
};

$lines = [];
foreach ($cases as $case) {
    $warnings = [];
    set_error_handler(static function (int $level, string $message) use (&$warnings, $levels, $normalize): bool {
        $warnings[] = ($levels[$level] ?? 'Error') . ': ' . $normalize($message);
        return true;
    });
    try {
        $case['result'] = $normalizeStrings($encode($render($case)));
    } catch (Throwable $e) {
        $case['error'] = [get_class($e), $e->getCode(), $normalize($e->getMessage())];
    } finally {
        restore_error_handler();
    }
    if ($warnings) {
        $case['warnings'] = $warnings;
    }
    if (isset($case['source']) && !mb_check_encoding($case['source'], 'UTF-8')) {
        $case['source'] = ['bytes', bin2hex($case['source'])];
    }
    $lines[] = json_encode($case, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR | JSON_INVALID_UTF8_SUBSTITUTE, 4096);
}

file_put_contents($argv[1], "{\"stubs\": " . json_encode($stubClasses, JSON_UNESCAPED_SLASHES) . ", \"constants\": " . json_encode((object)$constants, JSON_UNESCAPED_SLASHES) . ", \"cases\": [\n" . implode(",\n", $lines) . "\n]}\n");
fwrite(STDERR, sprintf("%d cases written\n", count($lines)));
