<?php

/*
 * Records what typo3/html-sanitizer (with masterminds/html5 and ext/dom on libxml2) makes of
 * payloads under declared behaviors, as expected output of the Rust port.
 *
 * Behaviors are declared as data ("specs") that oracle.rs rebuilds: the upstream scenario
 * tests, the CommonBuilder test data, the behavior API tests and hand-written edge cases, each
 * payload run through the CommonBuilder, a plain parse/serialize round trip and a behavior that
 * encodes every node with HTML5::saveHTML().
 *
 * Usage: Build/Scripts/rustOracle.sh html-sanitizer
 * The same output results with libxml2 2.13.9 (ghcr.io/typo3/core-testing-php82:1.15).
 */

use TYPO3\HtmlSanitizer\Behavior;
use TYPO3\HtmlSanitizer\Behavior\NodeInterface;
use TYPO3\HtmlSanitizer\Builder\CommonBuilder;
use TYPO3\HtmlSanitizer\Sanitizer;
use TYPO3\HtmlSanitizer\Tests\CommonBuilderTest;
use TYPO3\HtmlSanitizer\Tests\ScenarioTest;
use TYPO3\HtmlSanitizer\Visitor\CommonVisitor;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';
require __DIR__ . '/upstream/ScenarioTest.php';
require __DIR__ . '/upstream/CommonBuilderTest.php';
ini_set('memory_limit', '-1');
error_reporting(E_ALL & ~E_DEPRECATED & ~E_WARNING);

/** Valid UTF-8 as string, anything else as {"hex": ...}. */
function bytes(string $value): string|array
{
    return mb_check_encoding($value, 'UTF-8') ? $value : ['hex' => bin2hex($value)];
}

function buildValues(array $specs): array
{
    $values = [];
    foreach ($specs as $spec) {
        if (isset($spec['regexp'])) {
            $values[] = new Behavior\RegExpAttrValue($spec['regexp']);
        } elseif (isset($spec['dataset'])) {
            $values[] = new Behavior\DatasetAttrValue(...$spec['dataset']);
        } elseif (isset($spec['empty'])) {
            $values[] = new Behavior\EmptyAttrValue();
        } elseif (isset($spec['multiToken'])) {
            $values[] = new Behavior\MultiTokenAttrValue(...$spec['multiToken']);
        } elseif (isset($spec['uri'])) {
            $builder = (new Behavior\Attr\UriAttrValueBuilder())
                ->allowLocal($spec['uri']['local'] ?? false)
                ->allowSchemeLess($spec['uri']['schemeLess'] ?? false)
                ->allowSchemes(...($spec['uri']['schemes'] ?? []))
                ->allowDataMediaTypes(...($spec['uri']['dataMediaTypes'] ?? []));
            array_push($values, ...$builder->getValues());
        }
    }
    return $values;
}

function buildTag(array $spec): Behavior\Tag
{
    $tag = new Behavior\Tag($spec['name'], $spec['flags'] ?? null);
    $attrs = [];
    foreach ($spec['attrs'] ?? [] as $attrSpec) {
        $attr = new Behavior\Attr($attrSpec['name'], $attrSpec['flags'] ?? 0);
        $values = buildValues($attrSpec['values'] ?? []);
        $attrs[] = ($attrSpec['with'] ?? false) ? $attr->withValues(...$values) : $attr->addValues(...$values);
    }
    if ($attrs !== []) {
        $tag->addAttrs(...$attrs);
    }
    return $tag;
}

function buildHandler(string $name): Behavior\HandlerInterface
{
    return match ($name) {
        'asText' => new Behavior\Handler\AsTextHandler(),
        'handled' => new Behavior\Handler\ClosureHandler(
            static function (NodeInterface $node, ?DOMNode $domNode): ?\DOMNode {
                if ($domNode === null) {
                    return null;
                }
                return new DOMText(sprintf('Handled <%s>', $domNode->nodeName));
            }
        ),
        'delegate' => new Behavior\Handler\ClosureHandler(
            static function (NodeInterface $node, ?DOMNode $domNode): ?\DOMNode {
                if ($domNode === null) {
                    return null;
                }
                $newDocument = new \DOMDocument();
                $text = $newDocument->createTextNode($domNode->textContent);
                $span = $newDocument->createElement('div');
                $span->setAttribute('class', 'delegated');
                $span->appendChild($text);
                return $span;
            }
        ),
        'remove' => new Behavior\Handler\ClosureHandler(static fn(): ?\DOMNode => null),
    };
}

function buildSanitizer(array $spec): Sanitizer
{
    if (($spec['builder'] ?? null) === 'common') {
        return (new CommonBuilder())->build();
    }
    $behavior = (new Behavior())->withFlags($spec['flags'] ?? 0)->withName($spec['name'] ?? 'oracle');
    if (!empty($spec['tags'])) {
        $behavior = $behavior->withTags(...array_map('buildTag', $spec['tags']));
    }
    $nodes = [];
    foreach ($spec['nodes'] ?? [] as $nodeSpec) {
        if (isset($nodeSpec['comment'])) {
            $nodes[] = new Behavior\Comment($nodeSpec['comment']);
        } elseif (isset($nodeSpec['cdata'])) {
            $nodes[] = new Behavior\CdataSection($nodeSpec['cdata']);
        } elseif (isset($nodeSpec['handler'])) {
            $nodes[] = new Behavior\NodeHandler(
                buildTag($nodeSpec['handler']['node']),
                buildHandler($nodeSpec['handler']['handler']),
                $nodeSpec['handler']['flags'] ?? 0
            );
        }
    }
    if ($nodes !== []) {
        $behavior = $behavior->withNodes(...$nodes);
    }
    foreach ($spec['without'] ?? [] as $without) {
        $behavior = $behavior->withoutNodes($without === 'comment' ? new Behavior\Comment() : new Behavior\CdataSection());
    }
    $visitors = ($spec['visitors'] ?? ['common']) === [] ? [] : [new CommonVisitor($behavior)];
    return new Sanitizer($behavior, ...$visitors);
}

$cases = [];
$run = static function (string $group, string $name, array $spec, string $payload, ?string $expectation = null) use (&$cases): void {
    $case = ['group' => $group, 'name' => $name, 'spec' => $spec, 'payload' => bytes($payload)];
    try {
        $result = buildSanitizer($spec)->sanitize($payload);
        $case['result'] = bytes($result);
        if ($expectation !== null && $expectation !== $result) {
            fwrite(STDERR, "upstream expectation differs: $group $name\n");
        }
    } catch (\Throwable $e) {
        $case['error'] = ['class' => get_class($e), 'code' => $e->getCode()];
    }
    $cases[] = $case;
};

// ---- upstream ScenarioTest -------------------------------------------------------------------

foreach (ScenarioTest::allTagsAreRemovedOnMissingDeclarationDataProvider() as $index => [$payload, $expectation]) {
    $run('scenario', "allTagsAreRemovedOnMissingDeclaration #$index", [], $payload, $expectation);
}
foreach (ScenarioTest::tagFlagsAreProcessedDataProvider() as $index => [$flags, $payload, $expectation]) {
    $run('scenario', "tagFlagsAreProcessed #$index", [
        'flags' => Behavior::REMOVE_UNEXPECTED_CHILDREN,
        'tags' => [
            ['name' => 'i'],
            ['name' => 'div', 'flags' => $flags, 'attrs' => [['name' => 'data-test']]],
            ['name' => 'script', 'flags' => $flags, 'attrs' => [['name' => 'data-test']]],
        ],
    ], $payload, $expectation);
}
$handlerCases = [
    ['asText', 0, '&lt;div invalid-attr="value"&gt;&lt;i&gt;unexpected&lt;/i&gt;&lt;/div&gt;'],
    ['asText', Behavior\NodeHandler::PROCESS_DEFAULTS, '&lt;div&gt;&lt;/div&gt;'],
    ['asText', Behavior\NodeHandler::PROCESS_DEFAULTS | Behavior\NodeHandler::HANDLE_FIRST, '&lt;div invalid-attr="value"&gt;&lt;i&gt;unexpected&lt;/i&gt;&lt;/div&gt;'],
    ['handled', 0, 'Handled &lt;div&gt;'],
    ['handled', Behavior\NodeHandler::PROCESS_DEFAULTS, 'Handled &lt;div&gt;'],
    ['handled', Behavior\NodeHandler::PROCESS_DEFAULTS | Behavior\NodeHandler::HANDLE_FIRST, 'Handled &lt;div&gt;'],
    ['remove', 0, null],
    ['delegate', Behavior\NodeHandler::PROCESS_DEFAULTS, null],
];
foreach ($handlerCases as $index => [$handler, $flags, $expectation]) {
    $run('scenario', "tagIsHandled #$index", [
        'flags' => Behavior::REMOVE_UNEXPECTED_CHILDREN,
        'nodes' => [['handler' => ['node' => ['name' => 'div'], 'handler' => $handler, 'flags' => $flags]]],
    ], '<div invalid-attr="value"><i>unexpected</i></div>', $expectation);
}
$run('scenario', 'tagHandlingIsDelegated', [
    'flags' => Behavior::REMOVE_UNEXPECTED_CHILDREN,
    'tags' => [['name' => 'div', 'flags' => Behavior\Tag::ALLOW_CHILDREN]],
    'nodes' => [['handler' => ['node' => ['name' => 'my-placeholder'], 'handler' => 'delegate']]],
], '<div><my-placeholder><span class="inner">value</span></my-placeholder></div>', '<div><div class="delegated">value</div></div>');
foreach (ScenarioTest::commentsAreHandledDataProvider() as $label => [$allowed, $secure, $flags, $payload, $expectation]) {
    $run('scenario', "commentsAreHandled $label", [
        'flags' => $flags,
        'tags' => [['name' => 'div', 'flags' => Behavior\Tag::ALLOW_CHILDREN]],
        'nodes' => $allowed ? [['comment' => $secure ?? true]] : [],
        'without' => $allowed ? [] : ['comment'],
    ], $payload, $expectation);
}
foreach (ScenarioTest::cdataSectionsAreHandledDataProvider() as $label => [$allowed, $secure, $flags, $payload, $expectation]) {
    $run('scenario', "cdataSectionsAreHandled $label", [
        'flags' => $flags,
        'tags' => [['name' => 'div', 'flags' => Behavior\Tag::ALLOW_CHILDREN]],
        'nodes' => $allowed ? [['cdata' => $secure ?? true]] : [],
        'without' => $allowed ? [] : ['cdata'],
    ], $payload, $expectation);
}
$rawTextTags = [];
foreach (\Masterminds\HTML5\Elements::$html5 as $elementName => $elementFlags) {
    if (($elementFlags & \Masterminds\HTML5\Elements::TEXT_RAW) === \Masterminds\HTML5\Elements::TEXT_RAW) {
        $rawTextTags[] = ['name' => $elementName, 'flags' => Behavior\Tag::ALLOW_CHILDREN];
    }
}
foreach (ScenarioTest::rawTextElementsAreHandledDataProvider() as $label => [$payload, $expectation]) {
    $run('scenario', "rawTextElementsAreHandled $label", ['tags' => $rawTextTags], $payload, $expectation);
}
$jsonLd = [
    'flags' => Behavior::ENCODE_INVALID_TAG | Behavior::REMOVE_UNEXPECTED_CHILDREN,
    'tags' => [[
        'name' => 'script',
        'flags' => Behavior\Tag::PURGE_WITHOUT_ATTRS | Behavior\Tag::PURGE_WITHOUT_CHILDREN | Behavior\Tag::ALLOW_CHILDREN | Behavior\Tag::ALLOW_INSECURE_RAW_TEXT,
        'attrs' => [
            ['name' => 'id'],
            ['name' => 'type', 'flags' => Behavior\Attr::MANDATORY, 'values' => [['dataset' => ['application/ld+json']]]],
        ],
    ]],
];
foreach ([
    '<script>alert(1)</script>',
    '<script type>alert(2)</script>',
    '<script type="application/javascript">alert(2)</script>',
    '<script type="application/ecmascript">alert(3)</script>',
    '<script id="identifier">alert(1)</script>',
    '<script id="identifier" type="application/javascript">alert(2)</script>',
    '<script type="application/ld+json"></script>',
    '<script type="application/ld+json">alert(4)</script>',
    '<script type="application/ld+json">{"@id": "https://github.com/TYPO3/html-sanitizer"}</script>',
    '<script type="application/ld+json">{{"@type":"Answer","text":"Usually the answer is <b>42</b>."}</script>',
    '<script type="APPLICATION/LD+JSON">x</script>',
    '<script type="application/ld+json">  </script>',
    '<noscript><script type="application/ld+json">x</script></noscript>',
] as $index => $payload) {
    $run('scenario', "isJsonLdScriptAllowed #$index", $jsonLd, $payload);
}
$iframe = [
    'flags' => Behavior::ENCODE_INVALID_TAG | Behavior::REMOVE_UNEXPECTED_CHILDREN,
    'tags' => [[
        'name' => 'iframe',
        'attrs' => [
            ['name' => 'id'],
            ['name' => 'allow', 'with' => true, 'values' => [['multiToken' => [' ', 'fullscreen']]]],
            ['name' => 'sandbox', 'flags' => Behavior\Attr::MANDATORY, 'with' => true, 'values' => [
                ['empty' => true],
                ['multiToken' => [' ', 'allow-downloads', 'allow-modals', 'allow-orientation-lock', 'allow-pointer-lock', 'allow-popups', 'allow-scripts']],
            ]],
            ['name' => 'src', 'with' => true, 'values' => [['uri' => ['schemes' => ['http', 'https']]]]],
        ],
    ]],
];
foreach ([
    '<iframe src="https://example.org/"></iframe>',
    '<iframe src="https://example.org/" sandbox></iframe>',
    '<iframe src="https://example.org/" sandbox=""></iframe>',
    '<iframe src="https://example.org/" sandbox="allow-non-existing-property"></iframe>',
    '<iframe src="https://example.org/" allow="fullscreen" sandbox="allow-downloads allow-modals"></iframe>',
    '<iframe src="https://example.org/" sandbox="allow-downloads allow-modals allow-orientation-lock allow-pointer-lock allow-popups allow-scripts"></iframe>',
    '<iframe src="https://example.org/" sandbox="  allow-modals   allow-popups "></iframe>',
    '<iframe src="javascript:alert(1)" sandbox></iframe>',
    '<iframe src="HTTPS://example.org/" sandbox>inner <b>text</b></iframe>',
] as $index => $payload) {
    $run('scenario', "iframeSandboxIsAllowed #$index", $iframe, $payload);
}
$encodedAttributes = [
    'flags' => Behavior::REMOVE_UNEXPECTED_CHILDREN,
    'tags' => [
        ['name' => 'a', 'flags' => Behavior\Tag::ALLOW_CHILDREN, 'attrs' => [['name' => 'id'], ['name' => 'title']]],
        ['name' => 'div', 'flags' => Behavior\Tag::ALLOW_CHILDREN, 'attrs' => [['name' => 'data-value']]],
    ],
];
foreach (ScenarioTest::attributesAreEncodedDataProvider() as $label => [$payload, $expectation]) {
    $run('scenario', "attributesAreEncoded $label", $encodedAttributes, $payload, $expectation);
}
foreach ([
    "<a title='Hello \x80, Good morning'></a>",
    "<a title='Hello\xc2\xa0World'>x\xc2\xa0y</a>",
    '<a title="&lt;&gt;&amp;&quot;&apos;&#x27;&#96;">x</a>',
] as $index => $payload) {
    $run('scenario', "attributesAreEncoded extra #$index", $encodedAttributes, $payload);
}
$specialTags = [
    'flags' => Behavior::REMOVE_UNEXPECTED_CHILDREN,
    'tags' => [
        ['name' => 'style', 'flags' => Behavior\Tag::ALLOW_CHILDREN],
        ['name' => 'noscript', 'flags' => Behavior\Tag::ALLOW_CHILDREN],
        ['name' => 'p', 'flags' => Behavior\Tag::ALLOW_CHILDREN, 'attrs' => [['name' => 'id'], ['name' => 'test:id']]],
    ],
];
foreach (ScenarioTest::specialTagsAreHandledDataProvider() as $label => [$payload, $expectation]) {
    $run('scenario', "specialTagsAreHandled $label", $specialTags, $payload, $expectation);
}
$noscript = ['name' => 'noscript', 'flags' => Behavior\Tag::ALLOW_CHILDREN];
$styleDefault = ['name' => 'style', 'flags' => Behavior\Tag::ALLOW_CHILDREN];
$styleInsecure = ['name' => 'style', 'flags' => Behavior\Tag::ALLOW_CHILDREN | Behavior\Tag::ALLOW_INSECURE_RAW_TEXT];
$iframeDefault = ['name' => 'iframe', 'flags' => Behavior\Tag::ALLOW_CHILDREN];
$iframeInsecure = ['name' => 'iframe', 'flags' => Behavior\Tag::ALLOW_CHILDREN | Behavior\Tag::ALLOW_INSECURE_RAW_TEXT];
foreach ([
    [[$styleDefault], "<style>div::after{content:'<'}</style\t><img src=x onerror=alert(1)>"],
    [[$styleInsecure], "<style>div::after{content:'<'}</style\t><img src=x onerror=alert(1)>"],
    [[$iframeInsecure, $styleInsecure], '<iframe><style></iframe><img src="x" onerror="alert(1)"></style></iframe>'],
    [[$iframeDefault, $styleDefault], '<iframe><style></iframe><img src="x" onerror="alert(1)"></style></iframe>'],
    [[$noscript, $styleDefault], '<noscript><style></noscript><img src=x onerror=alert(2)></style></noscript>'],
    [[$noscript, $styleInsecure], '<noscript><style></noscript><img src=x onerror=alert(2)></style></noscript>'],
    [[$styleInsecure], "<style>a</STYLE\n\f >b"],
    [[$styleInsecure], '<style>a</styles>b</style>'],
    [[$styleInsecure], '<style>a</style'],
    [[$styleInsecure], '<style>&amp;<!--c--></style>'],
    [[$styleInsecure, $noscript], '<noscript><p><style>x</style></p></noscript>'],
] as $index => [$tags, $payload]) {
    $run('scenario', "insecureRawTextIsSanitized #$index", ['flags' => Behavior::REMOVE_UNEXPECTED_CHILDREN, 'tags' => $tags], $payload);
}

// ---- upstream CommonBuilderTest --------------------------------------------------------------

foreach (CommonBuilderTest::isSanitizedDataProvider() as $label => [$payload, $expectation]) {
    $run('common', "isSanitized $label", ['builder' => 'common'], $payload, $expectation);
}

// ---- hand-written payloads in three configurations -------------------------------------------

$payloads = require __DIR__ . '/payloads.php';
$configurations = [
    'common' => ['builder' => 'common'],
    'roundtrip' => ['visitors' => [], 'tags' => [
        ['name' => 'script', 'flags' => Behavior\Tag::ALLOW_INSECURE_RAW_TEXT],
        ['name' => 'xmp', 'flags' => Behavior\Tag::ALLOW_INSECURE_RAW_TEXT],
    ]],
    'encode' => ['flags' => Behavior::ENCODE_INVALID_TAG | Behavior::ENCODE_INVALID_COMMENT | Behavior::ENCODE_INVALID_CDATA_SECTION | Behavior::ENCODE_INVALID_PROCESSING_INSTRUCTION, 'without' => ['comment', 'cdata']],
];
foreach ($payloads as $label => $payload) {
    foreach ($configurations as $configuration => $spec) {
        $run($configuration, (string)$label, $spec, $payload);
    }
}

// ---- behavior API ----------------------------------------------------------------------------

$api = [];
$exception = static function (callable $callable): array {
    try {
        $callable();
        return ['result' => 'ok'];
    } catch (\Throwable $e) {
        return ['error' => ['class' => get_class($e), 'code' => $e->getCode(), 'message' => $e->getMessage()]];
    }
};
foreach ([
    [['same', 'same'], []], [['same', 'same'], ['same']], [[], ['same', 'same']], [['same'], ['same', 'same']],
    [['a', 'b'], ['B']], [['a'], ['b']], [['a', 'A'], []],
] as [$original, $additional]) {
    $api[] = ['kind' => 'behaviorTags', 'original' => $original, 'additional' => $additional] + $exception(static function () use ($original, $additional) {
        $behavior = new Behavior();
        if ($original !== []) {
            $behavior = $behavior->withTags(...array_map(static fn(string $name) => new Behavior\Tag($name), $original));
        }
        if ($additional !== []) {
            $behavior->withTags(...array_map(static fn(string $name) => new Behavior\Tag($name), $additional));
        }
    });
}
foreach ([
    [['same'], ['same']], [['same', 'same'], []], [['same', 'same'], ['same']], [[], ['same', 'same']], [['same'], ['same', 'same']],
    [['data-'], ['data-x']], [['data-x'], ['data-']], [['a'], ['A']], [['a', 'b'], ['c', 'b']], [['0'], ['0']],
] as [$original, $additional]) {
    $api[] = ['kind' => 'tagAttrs', 'original' => $original, 'additional' => $additional] + $exception(static function () use ($original, $additional) {
        $create = static fn(string $name) => new Behavior\Attr($name, str_ends_with($name, '-') ? Behavior\Attr::NAME_PREFIX : 0);
        $tag = new Behavior\Tag('tag');
        if ($original !== []) {
            $tag->addAttrs(...array_map($create, $original));
        }
        if ($additional !== []) {
            $tag->addAttrs(...array_map($create, $additional));
        }
    });
}
foreach ([[Behavior\Tag::PURGE_WITHOUT_CHILDREN], [Behavior\Tag::PURGE_WITHOUT_CHILDREN | Behavior\Tag::ALLOW_CHILDREN]] as [$flags]) {
    $api[] = ['kind' => 'tagFlags', 'flags' => $flags] + $exception(static fn() => new Behavior\Tag('tag', $flags));
}
foreach ([
    [Behavior\Attr::BLUNT, 'name', 'name'], [Behavior\Attr::BLUNT, 'name', 'other'], [Behavior\Attr::BLUNT, 'name', 'name-other'],
    [Behavior\Attr::NAME_PREFIX, 'name-', 'name-'], [Behavior\Attr::NAME_PREFIX, 'name-', 'name-other'], [Behavior\Attr::NAME_PREFIX, 'name-', 'name'],
    [Behavior\Attr::NAME_PREFIX, 'name-', 'other'], [Behavior\Attr::BLUNT, 'name', 'NAME'], [Behavior\Attr::BLUNT, 'Name', 'name'], [Behavior\Attr::NAME_PREFIX, 'data-', 'DATA-X'],
] as [$flags, $name, $given]) {
    $api[] = ['kind' => 'matchesName', 'flags' => $flags, 'name' => $name, 'given' => $given, 'result' => (new Behavior\Attr($name, $flags))->matchesName($given)];
}
$valueSets = [
    'a' => [['dataset' => ['a']]], 'b' => [['dataset' => ['b']]], 'ab' => [['dataset' => ['a', 'b']]],
    'a,ab' => [['dataset' => ['a']], ['dataset' => ['a', 'b']]], 'a,b' => [['dataset' => ['a']], ['dataset' => ['b']]],
    'a,b,ab' => [['dataset' => ['a']], ['dataset' => ['b']], ['dataset' => ['a', 'b']]], 'none' => [],
    'regexp' => [['regexp' => '#^x+$#']], 'badRegexp' => [['regexp' => '#(#']], 'empty' => [['empty' => true]],
    'tokens' => [['multiToken' => [',', 'x', 'y']]],
];
foreach ([Behavior\Attr::MATCH_ALL_VALUES, Behavior\Attr::BLUNT] as $flags) {
    foreach ($valueSets as $set => $values) {
        foreach (['a', 'b', 'c', '', 'xx', 'x,y', 'x,,y', ',', 'x,z'] as $given) {
            $api[] = ['kind' => 'matchesValue', 'flags' => $flags, 'values' => $values, 'given' => $given] + $exception(static function () use ($flags, $values, $given, &$result) {
                $attr = (new Behavior\Attr('test', $flags))->addValues(...buildValues($values));
                $result = $attr->matchesValue($given);
            });
            $api[count($api) - 1]['matches'] = $result ?? null;
            $result = null;
        }
    }
}
foreach ([[''], [' '], [' ', ''], [' ', '', '']] as $arguments) {
    $api[] = ['kind' => 'multiToken', 'arguments' => $arguments] + $exception(static fn() => new Behavior\MultiTokenAttrValue(...$arguments));
}
foreach ([
    ['local' => true], ['schemeLess' => true], ['schemes' => ['http', 'https', 'http']], ['schemes' => ['a.b', 'c#d']],
    ['dataMediaTypes' => ['image', 'image/png']], ['local' => true, 'schemeLess' => true, 'schemes' => ['ftp'], 'dataMediaTypes' => ['audio']],
] as $uri) {
    foreach (['/path', '//host/path', 'path', 'path:x', 'http://x', 'HTTP://x', 'ftp://x', 'data:image/png;base64,AA', 'data:image/png,AA', 'data:audio/x;,', 'data:text/html,x', 'a.b:x', 'c#d:x', 'javascript:alert(1)', ''] as $given) {
        $api[] = ['kind' => 'uri', 'uri' => $uri, 'given' => $given, 'matches' => array_map(static fn($value) => $value->matches($given), buildValues([['uri' => $uri]]))];
    }
}

file_put_contents($argv[1], json_encode(['cases' => $cases, 'api' => $api], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT | JSON_THROW_ON_ERROR) . "\n");
fwrite(STDERR, count($cases) . " cases, " . count($api) . " API cases\n");
