<?php

/*
 * Records what the HTML classes of typo3/cms-core return, as expected output of the Rust port:
 * HtmlParser, RteHtmlParser (both directions, with and without the HTML sanitizer), the
 * sanitizer builders, SimpleParser, HtmlCropper, LinkService and Richtext::getConfiguration().
 *
 * Inputs are the data providers of the upstream unit and functional tests plus hand-written
 * edge cases, and a payload list run through the processing configuration of the default RTE
 * preset (rte_ckeditor/Configuration/RTE/Processing.yaml).
 *
 * Usage: Build/Scripts/rustOracle.sh html
 */

use Psr\EventDispatcher\EventDispatcherInterface;
use Symfony\Component\DependencyInjection\Container;
use Symfony\Component\Yaml\Yaml;
use TYPO3\CMS\Core\Cache\Backend\TransientMemoryBackend;
use TYPO3\CMS\Core\Cache\Frontend\VariableFrontend;
use TYPO3\CMS\Core\Configuration\Loader\YamlFileLoader;
use TYPO3\CMS\Core\Configuration\Richtext;
use TYPO3\CMS\Core\Core\ApplicationContext;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\EventDispatcher\NoopEventDispatcher;
use TYPO3\CMS\Core\Html\HtmlCropper;
use TYPO3\CMS\Core\Html\HtmlParser;
use TYPO3\CMS\Core\Html\RteHtmlParser;
use TYPO3\CMS\Core\Html\SanitizerBuilderFactory;
use TYPO3\CMS\Core\Html\SimpleNode;
use TYPO3\CMS\Core\Html\SimpleParser;
use TYPO3\CMS\Core\Http\NormalizedParams;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\LinkHandling\LinkService;
use TYPO3\CMS\Core\Tests\Functional\Html\DefaultSanitizerBuilderTest;
use TYPO3\CMS\Core\Tests\Functional\Html\PreviewSanitizerBuilderTest;
use TYPO3\CMS\Core\Tests\Unit\Html\HtmlCropperTest;
use TYPO3\CMS\Core\Tests\Unit\Html\HtmlParserTest;
use TYPO3\CMS\Core\Tests\Unit\Html\Parser\ParserTest;
use TYPO3\CMS\Core\Tests\Unit\Html\RteHtmlParserTest;
use TYPO3\CMS\Core\Tests\Unit\Html\Visitor\UnwrapTagVisitorTest;
use TYPO3\CMS\Core\TypoScript\TypoScriptService;
use TYPO3\CMS\Core\Utility\GeneralUtility;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';
ini_set('memory_limit', '-1');
error_reporting(E_ALL & ~E_DEPRECATED & ~E_USER_DEPRECATED & ~E_WARNING & ~E_NOTICE);
if (!defined('LF')) {
    define('LF', "\n");
    define('CR', "\r");
    define('CRLF', "\r\n");
}

$defaultConfiguration = require $root . '/typo3/sysext/core/Configuration/DefaultConfiguration.php';
$GLOBALS['TYPO3_CONF_VARS']['SYS']['linkHandler'] = $defaultConfiguration['SYS']['linkHandler'];
$GLOBALS['TYPO3_CONF_VARS']['SYS']['htmlSanitizer'] = $defaultConfiguration['SYS']['htmlSanitizer'];
$GLOBALS['TYPO3_CONF_VARS']['SYS']['defaultScheme'] = 'https';
$container = new Container();
$container->set(EventDispatcherInterface::class, new NoopEventDispatcher());
GeneralUtility::setContainer($container);

/** A PHP value as JSON: arrays as key/value pairs, invalid UTF-8 as hex. */
function enc(mixed $value): mixed
{
    if (is_array($value)) {
        $pairs = [];
        foreach ($value as $key => $item) {
            $pairs[] = [is_int($key) ? $key : enc($key), enc($item)];
        }
        return ['a' => $pairs];
    }
    if (is_string($value)) {
        return mb_check_encoding($value, 'UTF-8') ? $value : ['hex' => bin2hex($value)];
    }
    if (is_object($value)) {
        return ['object' => get_class($value)];
    }
    if (is_float($value)) {
        return ['float' => (string)$value];
    }
    return $value;
}

$cases = [];
$record = static function (string $kind, array $args, callable $call) use (&$cases): void {
    $case = ['kind' => $kind, 'args' => array_map('enc', $args)];
    try {
        $case['result'] = enc($call());
    } catch (\Throwable $e) {
        $case['error'] = ['class' => get_class($e), 'code' => $e->getCode(), 'message' => mb_substr($e->getMessage(), 0, 300)];
    }
    $cases[] = $case;
};

$parser = new HtmlParser();
$cleanWithConfig = static function (array $tsConfig, string $content) use ($parser): string {
    $config = $parser->HTMLparserConfig($tsConfig);
    return $parser->HTMLcleaner($content, $config[0], $config[1], $config[2], $config[3]);
};

// ---- HtmlParser ------------------------------------------------------------------------------

$htmlCleaner = static function (string $content, array $tags, mixed $keepAll = 0, int $hsc = 0, array $addConfig = []) use ($record, $parser): void {
    $record('htmlCleaner', [$content, $tags, $keepAll, $hsc, $addConfig], static fn() => $parser->HTMLcleaner($content, $tags, $keepAll, $hsc, $addConfig));
};
$configAndClean = static function (array $tsConfig, string $content) use ($record, $cleanWithConfig): void {
    $record('configAndClean', [$tsConfig, $content], static fn() => $cleanWithConfig($tsConfig, $content));
};
foreach (HtmlParserTest::cDataWillRemainUnmodifiedDataProvider() as [$source]) {
    $htmlCleaner($source, [], 1);
}
foreach (HtmlParserTest::splitIntoBlockDataProvider() as [$tag, $content, $eliminate]) {
    $record('splitIntoBlock', [$tag, $content, $eliminate], static fn() => $parser->splitIntoBlock($tag, $content, $eliminate));
}
foreach (HtmlParserTest::htmlWithDifferentSingleTagsDataProvider() as [$example]) {
    $htmlCleaner($example, ['br' => true], 0);
}
foreach (HtmlParserTest::spanTagCorrectlyRemovedWhenRmTagIfNoAttribIsConfiguredDataProvider() as $arguments) {
    [$content] = $arguments;
    $useList = $arguments[2] ?? true;
    $configAndClean(['allowTags' => 'span', 'tags.' => ['span.' => [($useList ? 'allowedAttribs' : 'allowedAttribs.') => $useList ? 'id,data-something' : ['id', 'data-something'], 'rmTagIfNoAttrib' => 1]]], $content);
    $configAndClean(['allowTags' => 'span', 'tags.' => ['span.' => [($useList ? 'allowedAttribs' : 'allowedAttribs.') => $useList ? '0' : [0]]]], $content);
}
$configAndClean(['allowTags' => 'div,span', 'rmTagIfNoAttrib' => 'span', 'globalNesting' => 'div,span'], '<span></span><span id="test"><div></span></div>');
foreach (HtmlParserTest::fixAttribCanUseArrayAndStringNotationsDataProvider() as ['content' => $content, 'tsConfig' => $tsConfig]) {
    $configAndClean($tsConfig, $content);
}
foreach (HtmlParserTest::localNestingCorrectlyRemovesInvalidTagsDataProvider() as [$content]) {
    $configAndClean(['allowTags' => 'div,span,b,i', 'localNesting' => 'div,span,b,i'], $content);
}
foreach (HtmlParserTest::globalNestingCorrectlyRemovesInvalidTagsDataProvider() as [$content]) {
    $configAndClean(['allowTags' => 'span,div,b,i', 'globalNesting' => 'span,div,b,i'], $content);
}
foreach (HtmlParserTest::emptyTagsDataProvider() as [$stripOn, $tagList, $nbsp, $content]) {
    $configAndClean(['keepNonMatchedTags' => 1, 'stripEmptyTags' => $stripOn, 'stripEmptyTags.' => ['tags' => $tagList, 'treatNonBreakingSpaceAsEmpty' => $nbsp]], $content);
}
foreach (HtmlParserTest::stripEmptyTagsKeepsConfiguredTagsDataProvider() as [$tagList, $nbsp, $content]) {
    $configAndClean(['keepNonMatchedTags' => 1, 'stripEmptyTags' => 1, 'stripEmptyTags.' => ['keepTags' => $tagList, 'treatNonBreakingSpaceAsEmpty' => $nbsp]], $content);
}
foreach (HtmlParserTest::getFirstTagDataProvider() as [$string]) {
    $record('getFirstTag', [$string], static fn() => $parser->getFirstTag($string));
}
foreach (HtmlParserTest::getFirstTagNameDataProvider() as [$string, $preserve]) {
    $record('getFirstTagName', [$string, $preserve], static fn() => $parser->getFirstTagName($string, $preserve));
}
foreach (HtmlParserTest::removeFirstAndLastTagDataProvider() as [$string]) {
    $record('removeFirstAndLastTag', [$string], static fn() => $parser->removeFirstAndLastTag($string));
}
foreach (HtmlParserTest::getTagAttributesDataProvider() as [$tag]) {
    $record('getTagAttributes', [$tag, false], static fn() => $parser->get_tag_attributes($tag));
}
foreach (HtmlParserTest::getTagAttributesDecodesEntitiesDataProvider() as [$tag]) {
    $record('getTagAttributes', [$tag, true], static fn() => $parser->get_tag_attributes($tag, true));
}
foreach (HtmlParserTest::stripEmptyTagsDataProvider() as [$content, $tagList, $nbsp]) {
    $record('stripEmptyTags', [$content, $tagList, $nbsp, false], static fn() => $parser->stripEmptyTags($content, $tagList, $nbsp));
}
foreach (HtmlParserTest::prefixResourcePathDataProvider() as [$content, $prefix]) {
    $record('prefixResourcePath', [$prefix, $content, [], ''], static fn() => $parser->prefixResourcePath($prefix, $content));
}
foreach (ParserTest::nodesAreResolvedDataProvider() as [$html]) {
    $record('simpleParser', [$html], static fn() => array_map(static fn(SimpleNode $node) => [$node->getType(), $node->getIndex(), (string)$node, $node->getElementName()], SimpleParser::fromString($html)->getNodes()));
}

$edge = require __DIR__ . '/cases.php';
foreach ($edge['splitIntoBlock'] as [$tag, $content, $eliminate]) {
    $record('splitIntoBlock', [$tag, $content, $eliminate], static fn() => $parser->splitIntoBlock($tag, $content, $eliminate));
}
foreach ($edge['splitTags'] as [$tag, $content]) {
    $record('splitTags', [$tag, $content], static fn() => $parser->splitTags($tag, $content));
}
foreach ($edge['markup'] as $string) {
    $record('getFirstTag', [$string], static fn() => $parser->getFirstTag($string));
    $record('getFirstTagName', [$string, false], static fn() => $parser->getFirstTagName($string));
    $record('getFirstTagName', [$string, true], static fn() => $parser->getFirstTagName($string, true));
    $record('removeFirstAndLastTag', [$string], static fn() => $parser->removeFirstAndLastTag($string));
    $record('simpleParser', [$string], static fn() => array_map(static fn(SimpleNode $node) => [$node->getType(), $node->getIndex(), (string)$node, $node->getElementName()], SimpleParser::fromString($string)->getNodes()));
}
foreach ($edge['tags'] as $tag) {
    $record('getTagAttributes', [$tag, false], static fn() => $parser->get_tag_attributes($tag));
    $record('getTagAttributes', [$tag, true], static fn() => $parser->get_tag_attributes($tag, true));
}
foreach ($edge['compile'] as [$attributes, $meta]) {
    $record('compileTagAttribs', [$attributes, $meta], static fn() => $parser->compileTagAttribs($attributes, $meta));
}
foreach ($edge['cleaner'] as [$content, $tags, $keepAll, $hsc]) {
    $htmlCleaner($content, $tags, $keepAll, $hsc);
}
foreach ($edge['configs'] as $tsConfig) {
    $record('htmlParserConfig', [$tsConfig, []], static fn() => $parser->HTMLparserConfig($tsConfig));
    foreach ($edge['configContents'] as $content) {
        $configAndClean($tsConfig, $content);
    }
}
foreach ($edge['bidir'] as [$value, $dir]) {
    $record('bidir', [$value, $dir], static fn() => $parser->bidir_htmlspecialchars($value, $dir));
}
foreach ($edge['stripEmptyTags'] as [$content, $tagList, $nbsp, $keep]) {
    $record('stripEmptyTags', [$content, $tagList, $nbsp, $keep], static fn() => $parser->stripEmptyTags($content, $tagList, $nbsp, $keep));
}
foreach ($edge['prefix'] as [$prefix, $content, $alternatives, $suffix]) {
    $record('prefixResourcePath', [$prefix, $content, $alternatives, $suffix], static fn() => $parser->prefixResourcePath($prefix, $content, $alternatives, $suffix));
}

// ---- RteHtmlParser ---------------------------------------------------------------------------

$features = static function (bool $sanitize): void {
    $GLOBALS['TYPO3_CONF_VARS']['SYS']['features']['security.backend.htmlSanitizeRte'] = $sanitize;
};
$request = static function (?string $host): void {
    if ($host === null) {
        unset($GLOBALS['TYPO3_REQUEST']);
        return;
    }
    // Without a URI: Uri needs ext-intl, which php:8.3-cli does not have
    $authority = parse_url($host, PHP_URL_HOST) . (parse_url($host, PHP_URL_PORT) ? ':' . parse_url($host, PHP_URL_PORT) : '');
    $serverParams = ['HTTP_HOST' => $authority, 'HTTPS' => str_starts_with($host, 'https') ? 'on' : 'off', 'SCRIPT_NAME' => '/index.php'];
    $serverRequest = new ServerRequest(null, 'GET', 'php://input', [], $serverParams);
    $GLOBALS['TYPO3_REQUEST'] = $serverRequest->withAttribute('normalizedParams', new NormalizedParams($serverParams, [], '/instance/index.php', '/instance/'));
};
/**
 * A sequence of calls on one RteHtmlParser instance: [direction, value, options] each.
 */
$rte = static function (array $calls, bool $sanitize = false, ?string $host = 'http://localhost') use ($record, $features, $request): void {
    $record('rte', [$calls, $sanitize, $host], static function () use ($calls, $sanitize, $host, $features, $request) {
        $features($sanitize);
        $request($host);
        $subject = new RteHtmlParser(new NoopEventDispatcher());
        $results = [];
        foreach ($calls as [$direction, $value, $options]) {
            if ($value === null) {
                $value = end($results);
            }
            $results[] = $direction === 'db'
                ? $subject->transformTextForPersistence($value, $options)
                : $subject->transformTextForRichTextEditor($value, $options);
        }
        return $results;
    });
};
$procOptions = ['overruleMode' => 'default', 'allowTagsOutside' => 'hr,abbr,figure'];
foreach (RteHtmlParserTest::hrTagCorrectlyTransformedOnWayToDataBaseDataProvider() as [$content]) {
    $rte([['db', $content, $procOptions]]);
}
foreach (RteHtmlParserTest::hrTagCorrectlyTransformedOnWayToDatabaseAndBackToRteProvider() as [$content]) {
    $rte([['db', $content, $procOptions], ['rte', null, $procOptions]]);
}
foreach (RteHtmlParserTest::brTagCorrectlyTransformedOnWayToDatabaseAndBackToRteProvider() as [$content]) {
    $rte([['db', $content, $procOptions], ['rte', null, $procOptions]]);
}
foreach (RteHtmlParserTest::paragraphCorrectlyTransformedOnWayToDatabaseProvider() as [$content]) {
    $rte([['db', $content, $procOptions]]);
}
foreach (RteHtmlParserTest::lineBreakCorrectlyTransformedOnWayToRteProvider() as [$content]) {
    $rte([['rte', $content, $procOptions]]);
}
foreach (RteHtmlParserTest::paragraphCorrectlyTransformedOnWayToDatabaseAndBackToRteProvider() as [$content]) {
    $rte([['db', $content, $procOptions], ['rte', null, $procOptions]]);
}
foreach (RteHtmlParserTest::anchorCorrectlyTransformedOnWayToDatabaseProvider() as [$content]) {
    $rte([['db', $content, $procOptions]]);
}
foreach (RteHtmlParserTest::anchorCorrectlyTransformedOnWayToDatabaseAndBackToRTEProvider() as [$content]) {
    $rte([['db', $content, $procOptions], ['rte', null, $procOptions]]);
}
foreach (RteHtmlParserTest::singleQuoteEntityInAttributeIsNotDoubleEncodedOnWayToRteDataProvider() as [$content]) {
    $rte([['db', $content, $procOptions], ['rte', null, $procOptions], ['db', null, $procOptions]]);
    $rte([['rte', $content, $procOptions]]);
}
$rte([['rte', '<abbr>Allowed outside of p-tag</abbr>', $procOptions], ['rte', '<span>Not allowed outside of p-tag</span>', $procOptions]]);
foreach (RteHtmlParserTest::allowAttributesRestrictsAttributesOfParagraphTagsDataProvider() as [$options]) {
    $rte([['db', '<p class="a" id="b" title="c" dir="ltr">Text</p>', ['mode' => 'default'] + $options]]);
}
foreach (RteHtmlParserTest::paragraphWithSpaceAndEmbeddedContentIsKeptOnWayToDatabaseDataProvider() as [$content]) {
    $rte([['db', $content, ['mode' => 'default', 'allowTags' => 'audio,video,source,iframe,img']]]);
}
$rte([['rte', '<figure class="table">' . CRLF . '<table>Allowed outside of p-tag</table>' . CRLF . '</figure>', $procOptions], ['rte', '<figure class="table">' . CRLF . '<table>Allowed outside of p-tag</table>' . CRLF . '<figcaption>My Logo</figcaption></figure>', $procOptions]]);
$rte([['db', '<remove>Foo</remove><keep>Bar</keep>', ['mode' => 'default', 'allowTags' => 'keep']], ['db', '<remove>Foo</remove><keep>Bar</keep>', ['mode' => 'default', 'allowTags' => 'keep,remove']]]);

// The processing configuration of the default preset, as Richtext::getConfiguration() prepares it
$convert = static function (array $plain) use (&$convert): array {
    $typoScript = [];
    foreach ($plain as $key => $value) {
        if (is_array($value)) {
            if (!isset($typoScript[$key])) {
                $typoScript[$key] = 1;
            }
            $typoScript[$key . '.'] = $convert($value);
        } else {
            $typoScript[$key] = $value ?? '';
        }
    }
    return $typoScript;
};
$processing = Yaml::parseFile($root . '/typo3/sysext/rte_ckeditor/Configuration/RTE/Processing.yaml')['processing'];
$presetProc = $convert($processing);
$variants = [
    'preset' => $presetProc,
    'preset classes' => ['allowedClasses' => 'a, b', 'blockElementList' => 'DIV, P, TABLE'] + $presetProc,
    'preset no sanitize' => array_replace_recursive($presetProc, ['HTMLparser_db.' => ['htmlSanitize' => 0]]),
    'preset ts_links only' => ['overruleMode' => 'ts_links'] + $presetProc,
    'minimal' => ['overruleMode' => 'default'],
    'entry and exit' => ['overruleMode' => 'css_transform', 'entryHTMLparser_db' => 1, 'entryHTMLparser_db.' => ['allowTags' => 'p,b', 'keepNonMatchedTags' => 'protect'], 'exitHTMLparser_db' => 1, 'exitHTMLparser_db.' => ['tags.' => ['b' => 0]], 'entryHTMLparser_rte' => 1, 'entryHTMLparser_rte.' => ['htmlSpecialChars' => 1], 'exitHTMLparser_rte' => 1, 'exitHTMLparser_rte.' => ['allowTags' => 'p']],
];
foreach ($edge['rte'] as $content) {
    foreach ($variants as $name => $options) {
        $rte([['db', $content, $options], ['rte', null, $options]], true);
        if ($name === 'preset') {
            $rte([['db', $content, $options], ['rte', null, $options]], false);
            $rte([['rte', $content, $options]], false);
        }
    }
}
$rte([['db', '<p><a href="/x" style="background-color: yellow; border:2px red solid; color: black;" data-rte-error="x">l</a></p>', $presetProc]], true, null);
foreach ($edge['links'] as $href) {
    $content = '<p><a href="' . $href . '" title="t">link</a></p>';
    $rte([['db', $content, $presetProc], ['rte', null, $presetProc]], true);
    $rte([['db', $content, $presetProc]], false, null);
}

// ---- LinkService -----------------------------------------------------------------------------

foreach ($edge['links'] as $href) {
    $record('linkService', [$href], static function () use ($href) {
        $service = GeneralUtility::makeInstance(LinkService::class);
        $resolved = $service->resolve($href);
        return [$resolved, $service->asString($resolved)];
    });
}

// ---- sanitizer builders ----------------------------------------------------------------------

$sanitize = static function (string $builder, string $payload, ?string $host = 'http://localhost') use ($record, $request): void {
    $record('sanitize', [$builder, $payload, $host], static function () use ($builder, $payload, $host, $request) {
        $request($host);
        return (new SanitizerBuilderFactory())->build($builder)->build()->sanitize($payload);
    });
};
foreach (DefaultSanitizerBuilderTest::isSanitizedDataProvider() as [$payload]) {
    $sanitize('default', $payload);
}
foreach (PreviewSanitizerBuilderTest::isSanitizedDataProvider() as [$payload]) {
    $sanitize('preview', $payload);
}
foreach (UnwrapTagVisitorTest::unwrapTagsDataProvider() as [, $html]) {
    $sanitize('preview', $html);
}
foreach ($edge['sanitize'] as $payload) {
    foreach (['default', 'preview', 'i18n'] as $builder) {
        $sanitize($builder, $payload);
    }
    $sanitize('default', $payload, 'https://example.org:8080');
    $sanitize('default', $payload, null);
}
$sanitize('unknown', 'x');

// ---- HtmlCropper -----------------------------------------------------------------------------

$cropper = new HtmlCropper(new \Psr\Log\NullLogger());
$crop = static function (string $content, int $numberOfChars, string $replacement, bool $cropToSpace) use ($record, $cropper): void {
    $record('crop', [$content, $numberOfChars, $replacement, $cropToSpace], static fn() => $cropper->crop($content, $numberOfChars, $replacement, $cropToSpace));
};
$crop('бла', 3, '...', false);
foreach (HtmlCropperTest::cropWorksDataProvider() as ['content' => $content, 'numberOfChars' => $numberOfChars, 'replacementForEllipsis' => $replacement, 'cropToSpace' => $cropToSpace]) {
    $crop($content, $numberOfChars, $replacement, $cropToSpace);
}
foreach ($edge['crop'] as $content) {
    foreach ([-30, -5, -1, 0, 1, 5, 12, 30, 200] as $numberOfChars) {
        foreach ([false, true] as $cropToSpace) {
            $crop($content, $numberOfChars, '...', $cropToSpace);
        }
    }
}

// ---- Richtext::getConfiguration() ------------------------------------------------------------

$presets = [
    'presetA' => ['editor' => ['config' => ['a' => 1]], 'processing' => ['mode' => 'default', 'allowTags' => ['a', 'b'], 'HTMLparser_db' => ['noAttrib' => 'br', 'tags' => ['hr' => ['allowedAttribs' => ['class']]]]]],
    'presetB' => ['processing' => ['overruleMode' => 'css_transform', 'nested' => ['list' => [['x' => null], 'y']]]],
    'presetC' => ['editor' => ['x' => 'y']],
];
foreach ($edge['richtext'] as [$table, $field, $recordType, $tca, $rtePageTs]) {
    $record('richtext', [$table, $field, $recordType, $tca, $rtePageTs, $presets], static function () use ($table, $field, $recordType, $tca, $rtePageTs, $presets) {
        $GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets'] = array_combine(array_keys($presets), array_keys($presets));
        $loader = new readonly class ($presets) extends YamlFileLoader {
            public function __construct(private array $presets) {}
            public function load(string $fileName, int $flags = self::PROCESS_PLACEHOLDERS | self::PROCESS_IMPORTS): array
            {
                return $this->presets[$fileName];
            }
        };
        $richtext = new readonly class ($rtePageTs, $loader) extends Richtext {
            public function __construct(private array $rtePageTs, YamlFileLoader $loader)
            {
                parent::__construct(new NoopEventDispatcher(), new VariableFrontend('runtime', new TransientMemoryBackend()), $loader, new TypoScriptService());
            }
            protected function getRtePageTsConfigOfPid(int $pid): array
            {
                return $this->rtePageTs;
            }
        };
        return $richtext->getConfiguration($table, $field, 1, $recordType, $tca);
    });
}

// ---- GeneralUtility::sanitizeLocalUrl() -------------------------------------------------------

Environment::initialize(new ApplicationContext('Testing'), true, true, '/instance', '/instance/public', '/instance/var', '/instance/config', '/instance/public/index.php', 'UNIX');
$urls = [
    '', '0', '0a', '/', '/x', 'x', 'x/y?a=b#c', '#x', '?x', '.', '..', '../x', '../../x', '/../x', '/a/../x', '/sub/../x', '/sub/', '/sub', '/subx', '/sub/x', '/sub/%2e%2e/x', '/%2e%2e/x', '%2e%2e/%2e%2e/x',
    '//x', '///x', '/\\x', '\\x', '\\\\x', '%2F%2Fx', '%2Fx', '/%2Fx', '%5C%5Cx', '/%5Cx', '/%09/x', '/%0A/x', '%09//x', '%20//x', ' /x', '%20/x', '%09/x', '%0B/x', '%0A/x', '%00/x', "/x\n", '/ä', '/%C3%A4', '/a b', '/a%20b',
    'a:b', '/a:b', 'a*b', 'a%7Cb', 'a%22b', 'a%3Cb', 'a%3Eb', 'a%3Ab', 'a%5C%5Cb', 'a%5Cb', '/a%5C%5Cb', 'javascript:x', 'JAVASCRIPT:x', 'javascript%3Ax', 'mailto:a@host.local', 'data:x',
    'http://host.local/x', 'http://HOST.local/x', 'HTTP://host.local/x', 'http://host.local', 'http://host.local/', 'http://host.local/sub/x', 'http://host.local/subx', 'http://host.local/sub/../x', 'https://host.local/sub/x', 'ftp://host.local/sub/x',
    'http://host.local:80/sub/x', 'http://host.local:8080/sub/x', 'http://user@host.local/sub/x', 'http://user:pass@host.local/sub/x', 'http://:pass@host.local/sub/x', 'http://host.local@evil.example/sub/', 'http://host.local%2f@evil.example/sub/', 'http://host.local%2fsub%2f@evil.example/sub/',
    'http://evil.example/sub/x', 'http://host.local.evil.example/sub/', 'http:/host.local/sub/x', 'http:host.local/sub/x', 'http:///sub/x', 'http%3A//host.local/sub/x', 'http://host.local%5C@evil.example/sub/', '//host.local/sub/x', 'host.local/x',
    '/instance/x', '/instance', '/instance/../x', '/instancex', '/locked/x', '/locked', 'http://',
];
foreach ([['http://host.local/', '/', '/index.php'], ['http://host.local/sub/', '/sub/', '/sub/index.php'], ['https://host.local:8080/sub/', '/sub/', '/sub/typo3/index.php']] as [$siteUrl, $sitePath, $scriptName]) {
    foreach (['', '/locked'] as $lockRootPath) {
        $GLOBALS['TYPO3_CONF_VARS']['BE']['lockRootPath'] = $lockRootPath === '' ? [] : [$lockRootPath];
        $parts = parse_url($siteUrl);
        $server = ['HTTP_HOST' => $parts['host'] . (isset($parts['port']) ? ':' . $parts['port'] : ''), 'HTTPS' => $parts['scheme'] === 'https' ? 'on' : 'off', 'SCRIPT_NAME' => $scriptName, 'SCRIPT_FILENAME' => '/instance/public' . substr($scriptName, strlen($sitePath) - 1)];
        $params = new NormalizedParams($server, [], $server['SCRIPT_FILENAME'], '/instance/public');
        $localRequest = (new ServerRequest())->withAttribute('normalizedParams', $params);
        foreach ($urls as $url) {
            $record('localUrl', [$params->getSiteUrl(), $params->getSitePath(), $params->getScriptName(), $lockRootPath, $url], static fn() => GeneralUtility::sanitizeLocalUrl($url, $localRequest));
        }
    }
}

file_put_contents($argv[1], '{"cases": [' . "\n" . implode(",\n", array_map(static fn(array $case): string => json_encode($case, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), $cases)) . "\n]}\n");
if (false) file_put_contents($argv[1], json_encode(['cases' => $cases], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR) . "\n");
fwrite(STDERR, count($cases) . " cases\n");
