<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Attribute\AsAllowedCallable;
use TYPO3\CMS\Core\Cache\Backend\NullBackend;
use TYPO3\CMS\Core\Cache\CacheDataCollector;
use TYPO3\CMS\Core\Cache\CacheTag;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\DateTimeAspect;
use TYPO3\CMS\Core\Context\LanguageAspect;
use TYPO3\CMS\Core\Context\UserAspect;
use TYPO3\CMS\Core\Context\VisibilityAspect;
use TYPO3\CMS\Core\Context\WorkspaceAspect;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\RequestId;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Domain\DateTimeFactory;
use TYPO3\CMS\Core\EventDispatcher\NoopEventDispatcher;
use TYPO3\CMS\Core\Http\NormalizedParams;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Directive;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Site\Entity\Site;
use TYPO3\CMS\Core\Site\Entity\SiteLanguage;
use TYPO3\CMS\Core\TypoScript\AST\AstBuilder;
use TYPO3\CMS\Core\TypoScript\AST\Node\RootNode;
use TYPO3\CMS\Core\TypoScript\FrontendTypoScript;
use TYPO3\CMS\Core\TypoScript\Tokenizer\LossyTokenizer;
use TYPO3\CMS\Core\Utility\DebugUtility;
use TYPO3\CMS\Extbase\Utility\DebuggerUtility;
use TYPO3\CMS\Frontend\Authentication\FrontendUserAuthentication;
use TYPO3\CMS\Frontend\Cache\CacheInstruction;
use TYPO3\CMS\Frontend\ContentObject\ContentObjectRenderer;
use TYPO3\CMS\Frontend\ContentObject\Register;
use TYPO3\CMS\Frontend\ContentObject\RegisterStack;
use TYPO3\CMS\Frontend\Page\PageInformation;
use TYPO3\CMS\Frontend\Page\PageParts;
use TYPO3\CMS\Frontend\Tests\Functional\ContentObject\ContentObjectRendererTest as Upstream;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/../../schema/oracle/StoredSchema.php';

/**
 * User functions; the Rust test registers callbacks with the same behaviour.
 */
final class OracleUserFunctions
{
    private ?ContentObjectRenderer $cObj = null;

    public function setContentObjectRenderer(ContentObjectRenderer $cObj): void
    {
        $this->cObj = $cObj;
    }

    #[AsAllowedCallable]
    public function upper($content, array $conf): string
    {
        return strtoupper((string)$content) . ($conf['suffix'] ?? '');
    }

    #[AsAllowedCallable]
    public function describe($content, array $conf): string
    {
        return '[' . $content . '|' . implode(',', array_keys($conf)) . '|' . $this->cObj->getCurrentVal() . ']';
    }

    #[AsAllowedCallable]
    public function toUserInt($content, array $conf): string
    {
        $this->cObj->convertToUserIntObject();
        return 'converted';
    }

    #[AsAllowedCallable]
    public function fail($content, array $conf): string
    {
        throw new \RuntimeException('user function failed', 1733500001);
    }

    #[AsAllowedCallable]
    public function integer($content, array $conf): int
    {
        return 42;
    }

    #[AsAllowedCallable]
    public function nothing($content, array $conf): ?string
    {
        return null;
    }
}

/**
 * Records ContentObjectRenderer results (stdWrap, getData, cObjGetSingle, checkIf, ...) for
 * the Rust port.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ContentObjectRendererOracleTest.php
 */
final class ContentObjectRendererOracleTest extends FunctionalTestCase
{
    private const EXEC_TIME = 1733400000;
    private const USER = 'TYPO3\\CMS\\RustOracle\\Frontend\\OracleUserFunctions->';

    /** Wrappers of the image processing binaries that log their arguments and keep their output. */
    private const PROCESSOR_PATH = '/tmp/typo3-cobject-oracle-processor/';
    private const BINARIES = ['gm', 'convert', 'identify', 'composite'];
    private const MTIME = 1733300000;

    /** The files of `fileadmin/` in the order they are indexed (sys_file uid 1, 2, …). */
    private const FILES = [
        'images/team.jpg' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/team-t3board10.jpg',
        'images/portrait.jpg' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/kasper-skarhoj1.jpg',
        'images/logo.png' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/typo3-logo.png',
        'images/small.jpg' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.jpg',
        'images/sub/small.gif' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.gif',
        'documents/notes.txt' => ['content' => "Notes of the oracle\n"],
    ];

    /** The metadata of the default language by sys_file uid. */
    private const METADATA = [
        1 => ['title' => 'The team', 'description' => 'The team at work', 'alternative' => 'Team photo'],
        2 => ['title' => 'Portrait'],
        6 => ['title' => 'Notes'],
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['hash' => ['backend' => NullBackend::class]]]],
        'GFX' => ['processor' => 'ImageMagick', 'processor_path' => self::PROCESSOR_PATH],
    ];

    private array $database = [];

    private array $requests = [];
    private array $confs = [];
    private array $rows = [];
    private array $cases = [];

    #[Test]
    public function record(): void
    {
        date_default_timezone_set('UTC');
        $GLOBALS['EXEC_TIME'] = self::EXEC_TIME;
        $GLOBALS['SIM_EXEC_TIME'] = self::EXEC_TIME;
        $GLOBALS['SIM_ACCESS_TIME'] = self::EXEC_TIME;
        $GLOBALS['RUST_ORACLE'] = ['string' => 'global value', 'nested' => ['deep' => 'deep global', 'zero' => '0'], 'int' => 7, 'list' => [1, 2, 3]];
        putenv('RUST_ORACLE_ENV=env value');
        // The port renders the HTML dump of a web request, not the plain text of the CLI.
        DebugUtility::usePlainTextOutput(false);
        $context = $this->get(Context::class);
        $context->setAspect('date', new DateTimeAspect(DateTimeFactory::createFromTimestamp(self::EXEC_TIME)));
        $context->setAspect('workspace', new WorkspaceAspect(0));
        $context->setAspect('visibility', new VisibilityAspect(false, true));
        $context->setAspect('frontend.user', new UserAspect(new FrontendUserAuthentication(), [0, -2]));
        $context->setAspect('language', new LanguageAspect(1, 1, LanguageAspect::OVERLAYS_MIXED, [0]));
        $this->provideFiles();
        $this->createWrappers();
        $this->database = $this->fileTables();

        foreach ($this->caseDefinitions() as $case) {
            // The port works on UTF-8 strings; byte strings cannot be passed in.
            if (is_string($case['content'] ?? '') && !mb_check_encoding($case['content'] ?? '', 'UTF-8')) {
                continue;
            }
            $this->cases[] = $this->runCase($case);
        }

        date_default_timezone_set('UTC');
        $context->setAspect('date', new DateTimeAspect(DateTimeFactory::createFromTimestamp(self::EXEC_TIME)));
        $contextProperties = [];
        foreach ($this->contextProperties() as [$aspect, $property]) {
            try {
                $value = $context->getAspect($aspect)->get($property);
                $contextProperties[] = [$aspect, $property, self::encode(is_object($value) ? null : $value)];
            } catch (\Throwable) {
            }
        }
        $result = [
            'environment' => [
                'execTime' => self::EXEC_TIME,
                'timezone' => date_default_timezone_get(),
                'applicationContext' => (string)Environment::getContext(),
                'systemLocale' => (string)setlocale(LC_TIME, '0'),
                'requestId' => (string)$this->get(RequestId::class),
                'nonce' => $this->get(RequestId::class)->nonce->consumeInline(Directive::StyleSrcElem),
                'context' => $contextProperties,
                'globals' => self::encode(['RUST_ORACLE' => $GLOBALS['RUST_ORACLE']]),
                'env' => ['RUST_ORACLE_ENV' => getenv('RUST_ORACLE_ENV')],
                'currentScript' => Environment::getCurrentScript(),
                'publicPath' => Environment::getPublicPath(),
            ],
            'instance' => $this->instance(),
            'database' => $this->database,
            'files' => $this->fileList(),
            'requests' => $this->requests,
            'confs' => $this->confs,
            'rows' => $this->rows,
            'cases' => $this->cases,
        ];
        // One entry per line keeps the fixture small and its diffs readable.
        $flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION;
        $sections = [];
        foreach ($result as $name => $section) {
            if (in_array($name, ['environment', 'instance', 'database', 'files'], true)) {
                $sectionFlags = $name === 'instance' ? (($flags & ~JSON_THROW_ON_ERROR) | JSON_PARTIAL_OUTPUT_ON_ERROR) : $flags;
                $sections[] = json_encode($name, $flags) . ': ' . json_encode($section, $sectionFlags);
                continue;
            }
            $entries = [];
            foreach ($section as $key => $entry) {
                $entries[] = ($name === 'requests' ? json_encode((string)$key, $flags) . ': ' : '') . json_encode($entry, $flags);
            }
            [$open, $close] = $name === 'requests' ? ['{', '}'] : ['[', ']'];
            $sections[] = json_encode($name, $flags) . ': ' . $open . "\n" . implode(",\n", $entries) . "\n" . $close;
        }
        $json = str_replace(
            [Environment::getProjectPath(), rtrim(ORIGINAL_ROOT, '/')],
            ['/instance', '/repository'],
            "{\n" . implode(",\n", $sections) . "\n}\n"
        );
        file_put_contents(__DIR__ . '/../tests/fixtures/content-object-renderer.json', $json);
        self::assertNotEmpty($this->cases);
    }

    /**
     * What the Rust side boots an instance from: packages, database schema, TCA and the
     * configuration (typolink, parseFunc and the HTML sanitizer need them).
     */
    private function instance(): array
    {
        $packages = [];
        foreach ($this->get(\TYPO3\CMS\Core\Package\PackageManager::class)->getActivePackages() as $package) {
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
            ];
        }
        $schema = \TYPO3\CMS\RustOracle\Schema\StoredSchema::statements($this->get(\TYPO3\CMS\Core\Database\ConnectionPool::class)
            ->getConnectionByName(\TYPO3\CMS\Core\Database\ConnectionPool::DEFAULT_CONNECTION_NAME));
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'packages' => $packages,
            'schema' => $schema,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'BE' => [
                    'lockRootPath' => $GLOBALS['TYPO3_CONF_VARS']['BE']['lockRootPath'] ?? [],
                    'fileDenyPattern' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileDenyPattern'] ?? null,
                    'fileadminDir' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileadminDir'] ?? null,
                ],
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
            ],
        ];
    }

    private function contextProperties(): array
    {
        return [
            ['date', 'timestamp'], ['date', 'iso'], ['date', 'timezone'], ['date', 'full'], ['date', 'accessTime'],
            ['visibility', 'includeHiddenPages'], ['visibility', 'includeHiddenContent'], ['visibility', 'includeDeletedRecords'], ['visibility', 'includeScheduledRecords'],
            ['frontend.user', 'id'], ['frontend.user', 'username'], ['frontend.user', 'isLoggedIn'], ['frontend.user', 'isAdmin'], ['frontend.user', 'groupIds'], ['frontend.user', 'groupNames'],
            ['backend.user', 'id'], ['backend.user', 'username'], ['backend.user', 'isLoggedIn'], ['backend.user', 'isAdmin'], ['backend.user', 'groupIds'], ['backend.user', 'groupNames'],
            ['workspace', 'id'], ['workspace', 'isLive'], ['workspace', 'isOffline'],
            ['language', 'id'], ['language', 'contentId'], ['language', 'fallbackChain'], ['language', 'overlayType'], ['language', 'legacyLanguageMode'], ['language', 'legacyOverlayType'],
            ['typoscript', 'forcedTemplateParsing'],
        ];
    }

    /**
     * Runs one case on a fresh renderer and request.
     */
    private function runCase(array $case): array
    {
        $requestKey = $this->requestKey($case['request'] ?? []);
        $request = $this->buildRequest($this->requests[$requestKey]['spec']);
        $GLOBALS['EXEC_TIME'] = $case['execTime'] ?? self::EXEC_TIME;
        date_default_timezone_set($case['timezone'] ?? 'UTC');
        $this->get(Context::class)->setAspect('date', new DateTimeAspect(DateTimeFactory::createFromTimestamp(self::EXEC_TIME)));
        $row = $case['data'] ?? self::row();
        $subject = $this->get(ContentObjectRenderer::class);
        $subject->setRequest($request);
        $subject->start($row, 'tt_content');
        $subject->setCurrentVal('current value');
        $tagNames = static fn(ServerRequest $request): array => array_map(
            static fn(CacheTag $tag): string => $tag->name,
            $request->getAttribute('frontend.cache.collector')->getCacheTags()
        );
        $tagsBefore = $tagNames($request);

        $record = [
            'name' => $case['name'],
            'call' => $case['call'],
            'request' => $requestKey,
            'row' => $this->rowIndex($row),
        ];
        if (($case['execTime'] ?? self::EXEC_TIME) !== self::EXEC_TIME) {
            $record['execTime'] = $case['execTime'];
        }
        if (isset($case['timezone'])) {
            $record['timezone'] = $case['timezone'];
        }
        if ($case['unsupported'] ?? false) {
            $record['unsupported'] = true;
        }
        // FAL in the frontend reads the request of $GLOBALS['TYPO3_REQUEST']
        if ($case['globalRequest'] ?? false) {
            $record['globalRequest'] = true;
            $GLOBALS['TYPO3_REQUEST'] = $request;
        }
        foreach (['content', 'object', 'key', 'default', 'listNum', 'delimiter', 'labels', 'seconds'] as $field) {
            if (array_key_exists($field, $case)) {
                $record[$field] = self::encode($case[$field]);
            }
        }
        if (isset($case['conf'])) {
            $case['conf'] = self::typoScriptArray($case['conf']);
            $record['conf'] = $this->confIndex($case['conf']);
        }
        if (isset($case['source'])) {
            $record['source'] = self::encode($case['source']);
        }

        // Each case is a fresh request; upstream emits the debug stylesheet once per process.
        (static fn() => DebuggerUtility::$stylesheetEchoed = false)->bindTo(null, DebuggerUtility::class)();
        set_error_handler(static fn(): bool => true);
        ob_start();
        try {
            $result = match ($case['call']) {
                'stdWrap' => $subject->stdWrap($case['content'], $case['conf']),
                'cObjGetSingle' => $subject->cObjGetSingle($case['object'], $case['conf']),
                'getData' => $subject->getData($case['key'], ($case['pageRecord'] ?? false) ? null : $subject->data),
                'checkIf' => $subject->checkIf($case['conf']),
                'stdWrapValue' => $subject->stdWrapValue($case['key'], $case['conf'], $case['default']),
                'listNum' => $subject->listNum($case['content'], $case['listNum'], $case['delimiter']),
                'calcAge' => $subject->calcAge($case['seconds'], $case['labels']),
                'getGlobal' => $subject->getGlobal($case['key'], $case['source']),
                'mergeTSRef' => $subject->mergeTSRef(['tempKey' => $case['object'], 'tempKey.' => $case['conf']], 'tempKey'),
            };
            if ($case['call'] === 'getData' && ($case['pageRecord'] ?? false)) {
                $record['pageRecord'] = true;
            }
            $record['result'] = $case['call'] === 'mergeTSRef'
                ? ['tempKey' => $result['tempKey'], 'conf' => self::pairs($result['tempKey.'])]
                : self::encode(self::normalize($result));
        } catch (\Throwable $e) {
            if ($case['call'] === 'getData' && ($case['pageRecord'] ?? false)) {
                $record['pageRecord'] = true;
            }
            $record['error'] = [
                'class' => get_class($e),
                'code' => $e->getCode(),
                'engine' => $e instanceof \Error,
                'message' => $e->getMessage(),
            ];
        } finally {
            ob_end_clean();
            restore_error_handler();
            unset($GLOBALS['TYPO3_REQUEST']);
        }
        $executions = $this->executions();
        if ($executions !== []) {
            $record['executions'] = $executions;
        }

        $stack = $request->getAttribute('frontend.register.stack');
        $registers = (fn(): array => $this->registerStack)->call($stack);
        $current = $stack->current();
        $pageParts = $request->getAttribute('frontend.page.parts');
        $tagsAfter = $tagNames($request);
        $addedTags = array_values(array_diff($tagsAfter, $tagsBefore));
        sort($addedTags);
        $record['after'] = [
            'current' => self::encode(self::normalize($subject->getCurrentVal())),
            'register' => self::encode((fn(): array => $this->keyValues)->call($current)),
            'registerDepth' => count($registers),
            'notCached' => array_values(array_map(static fn(array $element): string => $element['type'], $pageParts->getNotCachedContentElementRegistry())),
            'cacheTags' => $addedTags,
        ];
        return $record;
    }

    private function rowIndex(array $row): int
    {
        $encoded = self::encode($row);
        $index = array_search($encoded, $this->rows, true);
        if ($index === false) {
            $this->rows[] = $encoded;
            $index = count($this->rows) - 1;
        }
        return $index;
    }

    private function confIndex(array $conf): int
    {
        $pairs = self::pairs($conf);
        $index = array_search($pairs, $this->confs, true);
        if ($index === false) {
            $this->confs[] = $pairs;
            $index = count($this->confs) - 1;
        }
        return $index;
    }

    /**
     * Registers a request variant (overrides of the default spec) and returns its key.
     */
    private function requestKey(array $overrides): string
    {
        $spec = array_replace(self::defaultRequestSpec(), $overrides);
        $key = $overrides === [] ? 'default' : substr(md5(serialize($overrides)), 0, 10);
        if (!isset($this->requests[$key])) {
            $request = $this->buildRequest($spec);
            $this->requests[$key] = ['spec' => $spec] + $this->describeRequest($request, $spec);
        }
        return $key;
    }

    private static function defaultRequestSpec(): array
    {
        return [
            'setup' => self::setupTypoScript(),
            'config' => "doctype = html5\n",
            'site' => 'default',
            'language' => 1,
            'server' => [
                'HTTP_HOST' => 'www.example.com',
                'HTTPS' => 'on',
                'SERVER_PORT' => '443',
                'REQUEST_URI' => '/de/products/shoes?foo=bar&nested%5Ba%5D=b',
                'QUERY_STRING' => 'foo=bar&nested%5Ba%5D=b',
                'SCRIPT_NAME' => '/index.php',
                'SCRIPT_FILENAME' => '/var/www/html/public/index.php',
                'DOCUMENT_ROOT' => '/var/www/html/public',
                'REMOTE_ADDR' => '192.0.2.10',
                'HTTP_USER_AGENT' => 'RustOracle/1.0',
                'HTTP_ACCEPT_LANGUAGE' => 'de-DE,de;q=0.9,en;q=0.5',
                'HTTP_REFERER' => 'https://referrer.example.org/start',
            ],
            'query' => ['foo' => 'bar', 'nested' => ['a' => 'b', 'c' => 'query c'], 'id' => '4', 'both' => 'from query'],
            'body' => ['posted' => 'post value', 'both' => 'from body', 'nested' => ['c' => 'body c']],
            'registers' => ['REG1' => 'register one', 'NUM' => 5, 'BOOL' => true, 'FLOAT' => 1.5, 'ZERO' => '0'],
            'proxy' => [],
            'lastChanged' => 1700000000,
            'pageRecord' => 4,
            'withPageInformation' => true,
        ];
    }

    private static function pages(): array
    {
        return [
            1 => ['uid' => 1, 'pid' => 0, 'title' => 'Root', 'nav_title' => '', 'media' => 'root.jpg', 'backend_layout' => '', 'backend_layout_next_level' => 'pagets__root', 'doktype' => 1, 'is_siteroot' => 1, 'abstract' => 'Root abstract'],
            2 => ['uid' => 2, 'pid' => 1, 'title' => 'Home', 'nav_title' => 'Start', 'media' => '', 'backend_layout' => '', 'backend_layout_next_level' => '', 'doktype' => 1, 'is_siteroot' => 1, 'abstract' => ''],
            3 => ['uid' => 3, 'pid' => 2, 'title' => 'Products', 'nav_title' => '', 'media' => 'products.jpg', 'backend_layout' => 'pagets__products', 'backend_layout_next_level' => 'pagets__sub', 'doktype' => 1, 'is_siteroot' => 0, 'abstract' => '0'],
            4 => ['uid' => 4, 'pid' => 3, 'title' => 'Shoes', 'nav_title' => 'Shoe shop', 'media' => '', 'backend_layout' => '', 'backend_layout_next_level' => '', 'doktype' => 1, 'is_siteroot' => 0, 'abstract' => 'All about shoes', 'tstamp' => 1700000000],
            5 => ['uid' => 5, 'pid' => 4, 'title' => 'Boots', 'nav_title' => '', 'media' => '', 'backend_layout' => '-1', 'backend_layout_next_level' => '', 'doktype' => 1, 'is_siteroot' => 0, 'abstract' => ''],
        ];
    }

    private static function row(): array
    {
        return [
            'uid' => 42,
            'pid' => 4,
            'CType' => 'text',
            'header' => 'Header <with> "quotes" & ampersand',
            'subheader' => '',
            'bodytext' => "First line\nSecond <b>bold</b> line\n\n<p>Paragraph</p>\nLast line",
            'title' => 'Title',
            'nav_title' => '',
            'zero' => '0',
            'empty' => '',
            'space' => '   ',
            'int' => 7,
            'intzero' => 0,
            'null' => null,
            'float' => 1.5,
            'true' => true,
            'false' => false,
            'list' => 'apple,banana,cherry',
            'html' => '<p class="text">Some <em>emphasized</em> &amp; text</p>',
            'tstamp' => 1700000000,
            'crdate' => 1600000000,
            'multi' => ['level1' => ['level2' => 'deep value', 'zero' => '0'], 'flat' => 'flat value'],
            'number' => '1234.5678',
            'umlauts' => 'Ärger über Öl und Süßes',
            'flex' => '',
        ];
    }

    private static function setupTypoScript(): string
    {
        return <<<'TS'
            config.doctype = html5
            lib.text = TEXT
            lib.text.value = Text from lib
            lib.text.wrap = <span>|</span>
            lib.reference =< lib.text
            lib.reference.value = Overridden reference
            lib.chain = < lib.reference
            lib.coa = COA
            lib.coa {
              10 = TEXT
              10.value = A
              20 = TEXT
              20.field = header
              20.htmlSpecialChars = 1
              wrap = <div>|</div>
            }
            lib.escaped\.dot = TEXT
            lib.escaped\.dot.value = escaped
            lib.parseFunc {
              makelinks = 1
              makelinks {
                http {
                  keep = path
                  extTarget = _blank
                }
                mailto {
                  keep = path
                }
              }
              tags {
                a = TEXT
                a {
                  current = 1
                  typolink {
                    parameter.data = parameters:href
                    title.data = parameters:title
                    target.data = parameters:target
                    ATagParams.data = parameters:allParams
                  }
                }
              }
              nonTypoTagStdWrap {
                HTMLparser = 1
                HTMLparser {
                  keepNonMatchedTags = 1
                  htmlSpecialChars = 2
                }
              }
            }
            lib.parseFunc_RTE < lib.parseFunc
            lib.parseFunc_RTE {
              externalBlocks = article, aside, blockquote, div, dd, dl, footer, header, nav, ol, section, table, ul, pre, figure, figcaption
              externalBlocks {
                ol {
                  stripNL = 1
                  stdWrap.parseFunc = < lib.parseFunc
                }
                ul {
                  stripNL = 1
                  stdWrap.parseFunc = < lib.parseFunc
                }
                pre {
                  stdWrap.parseFunc < lib.parseFunc
                }
                table {
                  stripNL = 1
                  stdWrap {
                    HTMLparser = 1
                    HTMLparser {
                      keepNonMatchedTags = 1
                    }
                  }
                  HTMLtableCells = 1
                  HTMLtableCells {
                    default.stdWrap {
                      parseFunc = < lib.parseFunc_RTE
                      parseFunc.nonTypoTagStdWrap.encapsLines {
                        nonWrappedTag =
                        innerStdWrap_all.ifBlank =
                      }
                    }
                  }
                }
                div {
                  stripNL = 1
                  callRecursive = 1
                }
                blockquote < .div
              }
              nonTypoTagStdWrap {
                encapsLines {
                  encapsTagList = p,pre,h1,h2,h3,h4,h5,h6,hr,dt
                  nonWrappedTag = P
                  innerStdWrap_all.ifBlank = &nbsp;
                }
              }
            }
            plugin.tx_oracle.value = plugin value
            TS;
    }

    private function buildRequest(array $spec): ServerRequest
    {
        $server = $spec['server'];
        $normalizedParams = NormalizedParams::createFromServerParams($server, $spec['proxy']);
        $request = (new ServerRequest('https://' . $server['HTTP_HOST'] . ($server['REQUEST_URI'] ?? '/'), 'GET', null, [], $server))
            ->withQueryParams($spec['query'])
            ->withParsedBody($spec['body'])
            ->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_FE)
            ->withAttribute('normalizedParams', $normalizedParams)
            ->withAttribute('frontend.cache.instruction', new CacheInstruction())
            ->withAttribute('frontend.cache.collector', new CacheDataCollector());

        $setup = self::parse($spec['setup']);
        $typoScript = new FrontendTypoScript(new RootNode(), [], [], []);
        $typoScript->setSetupTree($setup);
        $typoScript->setSetupArray($setup->toArray());
        $typoScript->setConfigArray(self::parse($spec['config'])->toArray());
        $request = $request->withAttribute('frontend.typoscript', $typoScript);

        $registerStack = new RegisterStack();
        foreach ($spec['registers'] as $key => $value) {
            $registerStack->current()->set((string)$key, $value);
        }
        $pageParts = new PageParts();
        $pageParts->setLastChanged($spec['lastChanged']);
        $request = $request->withAttribute('frontend.register.stack', $registerStack)->withAttribute('frontend.page.parts', $pageParts);

        if ($spec['withPageInformation']) {
            $pages = self::pages();
            $uid = $spec['pageRecord'];
            $rootLine = [];
            while ($uid > 0) {
                $rootLine[] = $pages[$uid];
                $uid = $pages[$uid]['pid'];
            }
            $rootLine = array_reverse($rootLine);
            krsort($rootLine);
            $localRootLine = [];
            foreach ($rootLine as $page) {
                array_unshift($localRootLine, $page);
                if ($page['uid'] === 2) {
                    break;
                }
            }
            $pageInformation = new PageInformation();
            $pageInformation->setId($spec['pageRecord']);
            $pageInformation->setContentFromPid($spec['pageRecord']);
            $pageInformation->setPageRecord($pages[$spec['pageRecord']]);
            $pageInformation->setRootLine($rootLine);
            $pageInformation->setLocalRootLine($localRootLine);
            $request = $request->withAttribute('frontend.page.information', $pageInformation);
        }

        if ($spec['site'] !== null) {
            $site = new Site('oracle', 2, self::siteConfiguration($spec['site']));
            $request = $request->withAttribute('site', $site);
            if ($spec['language'] !== null) {
                $request = $request->withAttribute('language', $site->getLanguageById($spec['language']));
            }
        }
        return $request;
    }

    private static function siteConfiguration(string $variant): array
    {
        $configuration = [
            'rootPageId' => 2,
            'base' => 'https://www.example.com/',
            'websiteTitle' => 'Oracle Site',
            'custom' => ['config' => ['nested' => 'nested site value'], 'list' => ['a', 'b']],
            'settings' => ['oracle' => ['setting' => 'site setting', 'number' => 3], 'flat' => 'flat setting'],
            'languages' => [
                ['languageId' => 0, 'title' => 'English', 'navigationTitle' => 'English', 'base' => '/', 'locale' => 'en_US.UTF-8', 'flag' => 'us'],
                ['languageId' => 1, 'title' => 'Deutsch', 'navigationTitle' => 'German', 'base' => '/de/', 'locale' => 'de_DE.UTF-8', 'flag' => 'de', 'hreflang' => 'de-DE', 'fallbackType' => 'fallback', 'fallbacks' => '0'],
                ['languageId' => 2, 'title' => 'Österreich', 'base' => '/at/', 'locale' => 'de-AT', 'flag' => 'at'],
                ['languageId' => 3, 'title' => 'Lëtzebuergesch', 'base' => '/lb/', 'locale' => 'lb', 'flag' => 'lu'],
                ['languageId' => 4, 'title' => 'Italiano', 'base' => '/it/', 'locale' => 'it_IT', 'flag' => 'it'],
                ['languageId' => 5, 'title' => 'Français', 'base' => '/fr/', 'locale' => 'fr_FR', 'flag' => 'fr', 'typo3Language' => 'fr_CA'],
                ['languageId' => 6, 'title' => 'Brasil', 'base' => '/br/', 'locale' => 'pt_BR', 'flag' => 'br'],
            ],
        ];
        if ($variant === 'english') {
            $configuration['languages'][1]['locale'] = 'en_GB';
        }
        return $configuration;
    }

    /**
     * What the Rust side needs to reconstruct the request.
     */
    private function describeRequest(ServerRequest $request, array $spec): array
    {
        $normalizedParams = $request->getAttribute('normalizedParams');
        $typoScript = $request->getAttribute('frontend.typoscript');
        $pageInformation = $request->getAttribute('frontend.page.information');
        $site = $request->getAttribute('site');
        $language = $request->getAttribute('language');
        $describeLanguage = static fn(SiteLanguage $language): array => [
            'typo3Language' => $language->getTypo3Language(),
            'locale' => [
                'name' => $language->getLocale()->getName(),
                'languageCode' => $language->getLocale()->getLanguageCode(),
                'countryCode' => $language->getLocale()->getCountryCode(),
                'posix' => $language->getLocale()->posixFormatted(),
            ],
            'configuration' => self::encode($language->toArray()),
        ];
        $settings = [];
        if ($site instanceof Site) {
            foreach (['oracle.setting', 'oracle.number', 'oracle', 'flat', 'missing'] as $key) {
                $settings[$key] = self::encode($site->getSettings()->get($key, ''));
            }
        }
        return [
            'setup' => self::pairs($typoScript->getSetupArray()),
            'config' => self::pairs($typoScript->getConfigArray()),
            'normalizedParams' => [
                'httpHost' => $normalizedParams->getHttpHost(),
                'requestHostOnly' => $normalizedParams->getRequestHostOnly(),
                'requestPort' => $normalizedParams->getRequestPort(),
                'pathInfo' => $normalizedParams->getPathInfo(),
                'queryString' => $normalizedParams->getQueryString(),
                'requestUri' => $normalizedParams->getRequestUri(),
                'httpReferer' => $normalizedParams->getHttpReferer(),
                'requestHost' => $normalizedParams->getRequestHost(),
                'requestUrl' => $normalizedParams->getRequestUrl(),
                'requestScript' => $normalizedParams->getRequestScript(),
                'requestDir' => $normalizedParams->getRequestDir(),
                'siteUrl' => $normalizedParams->getSiteUrl(),
                'siteScript' => $normalizedParams->getSiteScript(),
                'isHttps' => $normalizedParams->isHttps(),
                'isBehindReverseProxy' => $normalizedParams->isBehindReverseProxy(),
                'scriptName' => $normalizedParams->getScriptName(),
                'documentRoot' => $normalizedParams->getDocumentRoot(),
                'scriptFilename' => $normalizedParams->getScriptFilename(),
                'remoteAddress' => $normalizedParams->getRemoteAddress(),
                'remoteHost' => $normalizedParams->getRemoteHost(),
                'httpUserAgent' => $normalizedParams->getHttpUserAgent(),
                'httpAcceptLanguage' => $normalizedParams->getHttpAcceptLanguage(),
                'sitePath' => $normalizedParams->getSitePath(),
            ],
            'query' => self::encode($request->getQueryParams()),
            'body' => self::encode((array)$request->getParsedBody()),
            'registers' => self::encode($spec['registers']),
            'lastChanged' => $spec['lastChanged'],
            'page' => $pageInformation === null ? null : [
                'id' => $pageInformation->getId(),
                'contentFromPid' => $pageInformation->getContentFromPid(),
                'pageRecord' => self::encode($pageInformation->getPageRecord()),
                'rootLine' => self::encode($pageInformation->getRootLine()),
                'localRootLine' => self::encode($pageInformation->getLocalRootLine()),
            ],
            'site' => $site instanceof Site ? [
                'identifier' => $site->getIdentifier(),
                'base' => (string)$site->getBase(),
                'configuration' => self::encode($site->getConfiguration()),
                'settings' => $settings,
                'defaultLanguage' => $describeLanguage($site->getDefaultLanguage()),
            ] : null,
            'language' => $language instanceof SiteLanguage ? $describeLanguage($language) : null,
        ];
    }

    private static function parse(string $typoScript): RootNode
    {
        return (new AstBuilder(new NoopEventDispatcher()))->build((new LossyTokenizer())->tokenize($typoScript), new RootNode());
    }

    private static function ts(string $typoScript): array
    {
        return self::parse($typoScript)->toArray();
    }

    /**
     * Upstream data providers pass PHP scalars; TypoScript only knows strings.
     */
    private static function typoScriptArray(array $conf): array
    {
        $result = [];
        foreach ($conf as $key => $value) {
            if (is_array($value)) {
                $result[$key] = self::typoScriptArray($value);
            } elseif ($value !== null) {
                $result[$key] = is_bool($value) ? ($value ? '1' : '') : (string)$value;
            }
        }
        return $result;
    }

    private static function pairs(array $array): array
    {
        $pairs = [];
        foreach ($array as $key => $value) {
            $pairs[] = [(string)$key, is_array($value) ? self::pairs($value) : $value];
        }
        return $pairs;
    }

    private static function normalize(mixed $value): mixed
    {
        return is_string($value) ? preg_replace('/INT_SCRIPT\.[0-9a-f]{32}/', 'INT_SCRIPT.<hash>', $value) : $value;
    }

    private static function encode(mixed $value): mixed
    {
        if (is_string($value)) {
            return mb_check_encoding($value, 'UTF-8') ? $value : ['bytes' => base64_encode($value)];
        }
        if (is_float($value)) {
            return ['float' => is_finite($value) ? $value : (is_nan($value) ? 'NAN' : ($value > 0 ? 'INF' : '-INF'))];
        }
        if (is_array($value)) {
            $pairs = [];
            foreach ($value as $key => $item) {
                $pairs[] = [(string)$key, self::encode($item)];
            }
            return ['array' => $pairs];
        }
        if (is_object($value)) {
            return ['object' => get_class($value)] + ($value instanceof \Stringable ? ['string' => (string)$value] : []);
        }
        return $value;
    }

    private function caseDefinitions(): \Generator
    {
        yield from $this->upstreamCases();
        yield from $this->stdWrapGrid();
        yield from $this->typoScriptCases();
        yield from $this->contentObjectCases();
        yield from $this->getDataCases();
        yield from $this->checkIfCases();
        yield from $this->linkCases();
        yield from $this->parseFuncCases();
        yield from $this->fileCases();
        yield from $this->timeZoneCases();
    }

    /**
     * Dates in zones that change their clocks, one west of UTC, around both changes.
     */
    private function timeZoneCases(): \Generator
    {
        foreach (['Europe/Berlin' => [1774746000, 1792890000], 'America/New_York' => [1772953200, 1793512800]] as $zone => $changes) {
            foreach ($changes as $change) {
                $extra = ['timezone' => $zone, 'execTime' => $change + 40000];
                foreach ([-90000, -3600, -1, 0, 1800, 7200, 86400, 40000 - 86400 * 3, 40000 - 86399] as $offset) {
                    foreach ([
                        'date = Y-m-d H:i:s T I e P U', "date = d.m.Y H:i T e\ndate.GMT = 1", 'strftime = %Y-%m-%d %H:%M:%S %Z %z %j %V %s', 'age = 1', 'age = min|hrs|days|yrs|min|hour|day|year',
                    ] as $function) {
                        $content = (string)($change + $offset);
                        yield self::stdWrap($zone . ' ' . $function . ' of ' . $content, $content, self::ts($function), $extra);
                    }
                }
                $day = (new \DateTimeImmutable('@' . $change))->setTimezone(new \DateTimeZone($zone))->format('Y-m-d');
                foreach ([$day, $day . ' 01:30:00', $day . ' 02:30:00', $day . 'T03:30:00', $day . ' 02:30:00Z', 'today', 'tomorrow', 'yesterday', '-1 day', '+1 week', '-1 month', '-36 hours', '+45 minutes'] as $text) {
                    yield self::stdWrap($zone . ' strtotime of ' . $text . ' at ' . $change, $text, ['strtotime' => '1'], $extra);
                }
                foreach (['date', 'date:Y-m-d H:i:s T'] as $data) {
                    yield ['name' => $zone . ' getData ' . $data . ' at ' . $change, 'call' => 'getData', 'key' => $data] + $extra;
                }
            }
        }
    }

    /**
     * The files of `fileadmin/` with a fixed modification time, their storage and index with
     * metadata (German for one file), references of a record in the database and of the row
     * of the cases (uid 42).
     */
    private function provideFiles(): void
    {
        $root = rtrim(ORIGINAL_ROOT, '/');
        $fileadmin = $this->instancePath . '/fileadmin/';
        \TYPO3\CMS\Core\Utility\GeneralUtility::rmdir($fileadmin, true);
        foreach (self::FILES as $target => $source) {
            \TYPO3\CMS\Core\Utility\GeneralUtility::mkdir_deep(dirname($fileadmin . $target));
            if (is_array($source)) {
                file_put_contents($fileadmin . $target, $source['content']);
            } else {
                copy($root . '/' . $source, $fileadmin . $target);
            }
            touch($fileadmin . $target, self::MTIME);
        }
        $pool = $this->get(\TYPO3\CMS\Core\Database\ConnectionPool::class);
        $pool->getConnectionForTable('sys_file_storage')->insert('sys_file_storage', [
            'uid' => 1,
            'pid' => 0,
            'name' => 'fileadmin',
            'driver' => 'Local',
            'configuration' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF">'
                . '<field index="basePath"><value index="vDEF">fileadmin/</value></field>'
                . '<field index="pathType"><value index="vDEF">relative</value></field>'
                . '<field index="caseSensitive"><value index="vDEF">1</value></field>'
                . '</language></sheet></data></T3FlexForms>',
            'is_default' => 1,
            'is_browsable' => 1,
            'is_public' => 1,
            'is_writable' => 1,
            'is_online' => 1,
            'auto_extract_metadata' => 0,
        ]);
        foreach (array_keys(self::FILES) as $target) {
            $this->get(\TYPO3\CMS\Core\Resource\ResourceFactory::class)->retrieveFileOrFolderObject('fileadmin/' . $target);
        }
        $connection = $pool->getConnectionForTable('sys_file_metadata');
        foreach (self::METADATA as $file => $fields) {
            $connection->update('sys_file_metadata', $fields, ['file' => $file, 'sys_language_uid' => 0]);
        }
        $row = $connection->select(['*'], 'sys_file_metadata', ['file' => 2, 'sys_language_uid' => 0])->fetchAssociative();
        $connection->insert('sys_file_metadata', array_replace($row, [
            'uid' => 102,
            'sys_language_uid' => 1,
            'l10n_parent' => $row['uid'],
            'title' => 'Porträt',
        ]));
        $this->importCSVDataSet(__DIR__ . '/ContentFixtures/cobject-files.csv');
        // Indexing left the files with the metadata before these changes in the runtime cache
        $this->get(\TYPO3\CMS\Core\Cache\CacheManager::class)->getCache('runtime')->flush();
    }

    /** The tables of FAL and the content of the cases before the cases run. */
    private function fileTables(): array
    {
        $connection = $this->get(\TYPO3\CMS\Core\Database\ConnectionPool::class)
            ->getConnectionByName(\TYPO3\CMS\Core\Database\ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = [];
        foreach (['sys_file_storage', 'sys_file', 'sys_file_metadata', 'sys_file_reference', 'tt_content', 'sys_file_collection', 'sys_category', 'sys_category_record_mm'] as $table) {
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $tables[$table] = $queryBuilder->select('*')->from($table)->executeQuery()->fetchAllAssociative();
        }
        return $tables;
    }

    private function fileList(): array
    {
        $files = [];
        foreach (self::FILES as $target => $source) {
            $files['fileadmin/' . $target] = is_array($source)
                ? ['content' => base64_encode($source['content']), 'mtime' => self::MTIME]
                : ['source' => $source, 'mtime' => self::MTIME];
        }
        return $files;
    }

    private function createWrappers(): void
    {
        $path = self::PROCESSOR_PATH;
        \TYPO3\CMS\Core\Utility\GeneralUtility::rmdir($path, true);
        \TYPO3\CMS\Core\Utility\GeneralUtility::mkdir_deep($path . 'calls/');
        file_put_contents($path . 'counter', '0');
        $script = <<<'SH'
            #!/bin/sh
            dir=$(dirname "$0")
            name=$(basename "$0")
            n=$(cat "$dir/counter")
            echo $((n + 1)) > "$dir/counter"
            for argument in "$name" "$@"; do printf '%s\0' "$argument"; done > "$dir/calls/$n.argv"
            "/usr/bin/$name" "$@" > "$dir/calls/$n.stdout" 2> "$dir/calls/$n.stderr"
            status=$?
            echo "$status" > "$dir/calls/$n.status"
            cat "$dir/calls/$n.stdout"
            eval "last=\${$#}"
            if [ -f "$last" ]; then cp "$last" "$dir/calls/$n.out"; fi
            exit $status
            SH;
        foreach (self::BINARIES as $binary) {
            file_put_contents($path . $binary, $script . "\n");
            chmod($path . $binary, 0755);
        }
    }

    /** The executions of the wrappers since the last call, with the output files they wrote. */
    private function executions(): array
    {
        $path = self::PROCESSOR_PATH;
        $executions = [];
        $count = (int)@file_get_contents($path . 'counter');
        for ($n = 0; $n < $count; $n++) {
            $argv = explode("\0", rtrim((string)file_get_contents($path . 'calls/' . $n . '.argv'), "\0"));
            $output = is_file($path . 'calls/' . $n . '.out') ? (string)file_get_contents($path . 'calls/' . $n . '.out') : null;
            $executions[] = [
                'argv' => $argv,
                'status' => (int)trim((string)file_get_contents($path . 'calls/' . $n . '.status')),
                'stdout' => (string)file_get_contents($path . 'calls/' . $n . '.stdout'),
                'output' => $output === null ? null : base64_encode($output),
            ];
        }
        if ($count > 0) {
            \TYPO3\CMS\Core\Utility\GeneralUtility::rmdir($path . 'calls', true);
            \TYPO3\CMS\Core\Utility\GeneralUtility::mkdir_deep($path . 'calls/');
            file_put_contents($path . 'counter', '0');
        }
        return $executions;
    }

    /**
     * FILES, IMAGE, IMG_RESOURCE, getData file: and typolink to files and folders with the files
     * of `fileadmin/` (uids: 1 team.jpg, 2 portrait.jpg, 3 logo.png, 4 small.jpg, 5 sub/small.gif,
     * 6 notes.txt; references 1, 2 of record 1 and 3, 4 (hidden), 5 of the row of the cases).
     */
    private function fileCases(): \Generator
    {
        $name = "renderObj = TEXT\nrenderObj.data = file:current:name\nrenderObj.wrap = |,";
        $objects = [
            'FILES references by uid' => ['FILES', "references = 1,5,999\n" . $name],
            'FILES references of a record' => ['FILES', "references.table = tt_content\nreferences.uid = 1\nreferences.fieldName = image\nrenderObj = TEXT\nrenderObj.data = file:current:title\nrenderObj.wrap = [|]"],
            'FILES references of the current record' => ['FILES', "references.fieldName = image\nrenderObj = TEXT\nrenderObj.data = file:current:uid\nrenderObj.wrap = |,"],
            'FILES references without fieldName' => ['FILES', "references.table = tt_content\n" . $name],
            'FILES files' => ['FILES', "files = 3,1,999\nrenderObj = TEXT\nrenderObj.data = file:current:uid\nrenderObj.wrap = |,"],
            'FILES files stdWrap' => ['FILES', "files.data = register:NUM\n" . $name],
            'FILES folder' => ['FILES', "folders = 1:/images/\n" . $name],
            'FILES folder recursive' => ['FILES', "folders = 1:/images/\nfolders.recursive = 1\nsorting = name\nrenderObj = TEXT\nrenderObj.data = file:current:identifier\nrenderObj.wrap = |,"],
            'FILES missing folder' => ['FILES', "folders = 1:/missing/,1:/documents/\n" . $name],
            'FILES sorting descending' => ['FILES', "files = 1,2,3,4\nsorting = name\nsorting.direction = desc\n" . $name],
            'FILES sorting by size' => ['FILES', "files = 1,2,3,4\nsorting = size\n" . $name],
            'FILES sorting by title' => ['FILES', "references = 1,2,5\nsorting = title\n" . $name],
            'FILES begin and maxItems' => ['FILES', "files = 1,2,3,4\nbegin = 1\nmaxItems = 2\n" . $name],
            'FILES collections' => ['FILES', "collections = 1,2,3,4,5,999\nrenderObj = TEXT\nrenderObj.data = file:current:title // file:current:name\nrenderObj.wrap = |,"],
            'FILES collections sorted' => ['FILES', "collections.field = int\ncollections.wrap = 1,|\nsorting = name\n" . $name],
            'FILES collection of an unknown type' => ['FILES', "collections = 6\n" . $name],
            'FILES begin beyond' => ['FILES', "files = 1,2\nbegin = 5\n" . $name],
            'FILES option split' => ['FILES', "files = 1,2,3,4\nrenderObj = TEXT\nrenderObj.data = file:current:name\nrenderObj.wrap = <first>|</first> |*| <mid>|</mid> |*| <last>|</last>"],
            'FILES registers' => ['FILES', "files = 1,2,3\nmaxItems = 2\nrenderObj = TEXT\nrenderObj.data = register:FILE_NUM_CURRENT\nrenderObj.wrap = |/{register:FILES_COUNT},\nrenderObj.insertData = 1"],
            'FILES stdWrap' => ['FILES', "files = 1\nrenderObj = TEXT\nrenderObj.value = x\nstdWrap.wrap = <div>|</div>"],
            'FILES if' => ['FILES', "files = 1\nif.isTrue = 0\n" . $name],
            'FILES no files' => ['FILES', "files = 999\n" . $name . "\nstdWrap.wrap = <div>|</div>"],
            'FILES file properties' => ['FILES', "files = 1,6\nrenderObj = COA\nrenderObj.wrap = <p>|</p>\nrenderObj.10 = TEXT\nrenderObj.10.data = file:current:size\nrenderObj.20 = TEXT\nrenderObj.20.data = file:current:sha1\nrenderObj.20.noTrimWrap = | ||\nrenderObj.30 = TEXT\nrenderObj.30.data = file:current:extension\nrenderObj.30.noTrimWrap = | ||\nrenderObj.40 = TEXT\nrenderObj.40.data = file:current:mimetype\nrenderObj.40.noTrimWrap = | ||\nrenderObj.50 = TEXT\nrenderObj.50.data = file:current:publicUrl\nrenderObj.50.noTrimWrap = | ||\nrenderObj.60 = TEXT\nrenderObj.60.data = file:current:title\nrenderObj.60.noTrimWrap = | ||\nrenderObj.70 = TEXT\nrenderObj.70.data = file:current:width\nrenderObj.70.noTrimWrap = | ||\nrenderObj.80 = TEXT\nrenderObj.80.data = file:current:originalUid\nrenderObj.80.noTrimWrap = | [|]|"],
            'FILES reference properties' => ['FILES', "references = 1,2\nrenderObj = COA\nrenderObj.wrap = <p>|</p>\nrenderObj.10 = TEXT\nrenderObj.10.data = file:current:title\nrenderObj.20 = TEXT\nrenderObj.20.data = file:current:description\nrenderObj.20.noTrimWrap = | ||\nrenderObj.30 = TEXT\nrenderObj.30.data = file:current:alternative\nrenderObj.30.noTrimWrap = | ||\nrenderObj.40 = TEXT\nrenderObj.40.data = file:current:link\nrenderObj.40.noTrimWrap = | ||\nrenderObj.50 = TEXT\nrenderObj.50.data = file:current:uid\nrenderObj.50.noTrimWrap = | ||\nrenderObj.60 = TEXT\nrenderObj.60.data = file:current:originalUid\nrenderObj.60.noTrimWrap = | ||\nrenderObj.70 = TEXT\nrenderObj.70.data = file:current:name\nrenderObj.70.noTrimWrap = | ||"],
            'FILES contents' => ['FILES', "files = 6\nrenderObj = TEXT\nrenderObj.data = file:current:contents"],
            'FILES nested IMAGE' => ['FILES', "references = 1,2\nrenderObj = IMAGE\nrenderObj.file.import.data = file:current:uid\nrenderObj.file.treatIdAsReference = 1\nrenderObj.file.width = 60\nrenderObj.altText.data = file:current:alternative"],
            'FILES nested IMAGE cropVariant' => ['FILES', "references = 1\nrenderObj = IMAGE\nrenderObj.file.import.data = file:current:uid\nrenderObj.file.treatIdAsReference = 1\nrenderObj.file.width = 60\nrenderObj.file.cropVariant = wide"],
            'IMAGE by uid' => ['IMAGE', "file = 1\nfile.width = 100"],
            'IMAGE by path' => ['IMAGE', "file = fileadmin/images/logo.png"],
            'IMAGE by combined identifier' => ['IMAGE', "file = 1:/images/portrait.jpg\nfile.maxW = 50\naltText = Alt\ntitleText = Title"],
            'IMAGE reference' => ['IMAGE', "file = 5\nfile.treatIdAsReference = 1\nfile.width = 80"],
            'IMAGE reference with crop' => ['IMAGE', "file = 1\nfile.treatIdAsReference = 1\nfile.width = 80"],
            'IMAGE missing path' => ['IMAGE', "file = fileadmin/images/missing.jpg"],
            'IMAGE missing uid' => ['IMAGE', "file = 999"],
            'IMAGE not an image' => ['IMAGE', "file = 6"],
            'IMAGE params useAlt' => ['IMAGE', "file = 3\nparams = class=\"x\"\naltText = Alt\nemptyTitleHandling = useAlt"],
            'IMAGE keepEmpty' => ['IMAGE', "file = 3\nemptyTitleHandling = keepEmpty\nparams = data-x"],
            'IMAGE crop numbers' => ['IMAGE', "file = 1\nfile.crop = 10,20,300,200\nfile.width = 150"],
            'IMAGE crop json' => ['IMAGE', "file = 1\nfile.crop = {\"default\":{\"cropArea\":{\"x\":0.1,\"y\":0.1,\"width\":0.5,\"height\":0.5}}}"],
            'IMAGE crop stdWrap' => ['IMAGE', "file = 2\nfile.crop.wrap = 0,0,|\nfile.crop.value = 100,100\nfile.width = 40"],
            'IMAGE ext' => ['IMAGE', "file = 4\nfile.ext = png\nfile.width = 50"],
            'IMAGE minW maxH' => ['IMAGE', "file = 3\nfile.minW = 300\nfile.maxH = 80"],
            'IMAGE noScale' => ['IMAGE', "file = 2\nfile.width = 100\nfile.noScale = 1"],
            'IMAGE params of processing' => ['IMAGE', "file = 4\nfile.params = -rotate 90"],
            'IMAGE linkWrap' => ['IMAGE', "file = 3\nlinkWrap = <a href=\"#{1}\">|</a>"],
            'IMAGE wrap and stdWrap' => ['IMAGE', "file = 3\nwrap = <p>|</p>\nstdWrap.wrap = <div>|</div>"],
            'IMAGE layout' => ['IMAGE', "file = 3\nlayoutKey = custom\nlayout.custom.element = <picture>###SOURCECOLLECTION###<img src=\"###SRC###\" ###ALTPARAMS###></picture>\nlayout.custom.source = <source srcset=\"###SRC###\" media=\"###MEDIAQUERY###\">\nsourceCollection.small.maxW = 100\nsourceCollection.small.mediaQuery = (max-width: 400px)\nsourceCollection.retina.maxW = 100\nsourceCollection.retina.pixelDensity = 2\nsourceCollection.retina.mediaQuery = (min-resolution: 2dppx)"],
            'IMAGE if' => ['IMAGE', "file = 3\nif.isTrue = 0"],
            'IMAGE imageLinkWrap typolink' => ['IMAGE', "file = 2\nfile.width = 40\nimageLinkWrap = 1\nimageLinkWrap.enable = 1\nimageLinkWrap.file.override = 2\nimageLinkWrap.typolink.parameter = https://example.com/"],
            'IMAGE imageLinkWrap showpic' => ['IMAGE', "file = 2\nfile.width = 40\nimageLinkWrap = 1\nimageLinkWrap.enable = 1\nimageLinkWrap.file.override = 2\nimageLinkWrap.width = 200m\nimageLinkWrap.bodyTag = <body>\nimageLinkWrap.title = Big"],
            'IMAGE imageLinkWrap directImageLink' => ['IMAGE', "file = 2\nfile.width = 40\nimageLinkWrap = 1\nimageLinkWrap.enable = 1\nimageLinkWrap.file.override = 2\nimageLinkWrap.directImageLink = 1\nimageLinkWrap.width = 100"],
            'IMAGE imageLinkWrap popup' => ['IMAGE', "file = 2\nfile.width = 40\nimageLinkWrap = 1\nimageLinkWrap.enable = 1\nimageLinkWrap.file.override = 2\nimageLinkWrap.JSwindow = 1\nimageLinkWrap.JSwindow.expand = 20,30\nimageLinkWrap.JSwindow.params = status=1,menubar=,resizable=1\nimageLinkWrap.width = 150"],
            'IMAGE imageLinkWrap disabled' => ['IMAGE', "file = 3\nimageLinkWrap = 1\nimageLinkWrap.enable = 0"],
            'IMG_RESOURCE crop scaling' => ['IMG_RESOURCE', "file = 1\nfile.width = 60c\nfile.height = 60c"],
            'IMG_RESOURCE import' => ['IMG_RESOURCE', "file = logo.png\nfile.import = fileadmin/images/\nfile.import.override = logo.png\nfile.width = 30"],
            'IMG_RESOURCE stdWrap' => ['IMG_RESOURCE', "file = 4\nstdWrap.wrap = url(|)"],
            'IMG_RESOURCE missing' => ['IMG_RESOURCE', "file = fileadmin/missing.png"],
            'IMG_RESOURCE empty' => ['IMG_RESOURCE', ''],
            'IMG_RESOURCE sample and frame' => ['IMG_RESOURCE', "file = 1\nfile.width = 50\nfile.sample = 1\nfile.frame = 0"],
            'IMG_RESOURCE stripProfile' => ['IMG_RESOURCE', "file = 4\nfile.width = 70\nfile.stripProfile = 0"],
            'IMG_RESOURCE GIFBUILDER' => ['IMG_RESOURCE', "file = GIFBUILDER\nfile.XY = 10,10", true],
        ];
        foreach ($objects as $caseName => $definition) {
            $extra = ['globalRequest' => true];
            if (!empty($definition[2])) {
                $extra['unsupported'] = true;
            }
            yield ['name' => 'file cObject ' . $caseName, 'call' => 'cObjGetSingle', 'object' => $definition[0], 'conf' => self::ts($definition[1])] + $extra;
        }
        foreach (['file:1:name', 'file:1:size', 'file:1:title', 'file:2:title', 'file:1:width', 'file:999:name', 'file:current:name', 'file:1:publicUrl', 'file:1:originalUid', 'file:1:uid', 'file:6:contents', 'file:x:name', 'file : 1 : extension', 'file:1:mimetype', 'file:1:sha1'] as $key) {
            yield ['name' => 'file getData ' . $key, 'call' => 'getData', 'key' => $key, 'globalRequest' => true];
        }
        $links = [
            'file' => "typolink.parameter = t3://file?uid=1",
            'file by identifier' => "typolink.parameter = t3://file?identifier=1:/images/logo.png",
            'missing file' => "typolink.parameter = t3://file?uid=999",
            'folder' => "typolink.parameter = t3://folder?storage=1&identifier=/images/",
            'missing folder' => "typolink.parameter = t3://folder?storage=1&identifier=/missing/",
            'file path' => "typolink.parameter = fileadmin/images/logo.png",
            'folder path' => "typolink.parameter = fileadmin/images/",
            'file with fragment target and class' => "typolink.parameter = t3://file?uid=2#part _blank image-link \"Portrait\"",
            'file absolute' => "typolink.parameter = t3://file?uid=3\ntypolink.forceAbsoluteUrl = 1",
            'file target of the configuration' => "typolink.parameter = t3://file?uid=3\ntypolink.fileTarget = _self",
            'file url only' => "typolink.parameter = t3://file?uid=3\ntypolink.returnLast = url",
            'legacy file uid' => "typolink.parameter = file:2",
            'legacy combined identifier' => "typolink.parameter = 1:/images/logo.png",
            'legacy missing file uid' => "typolink.parameter = file:999",
        ];
        foreach ($links as $caseName => $typoScript) {
            yield self::stdWrap('file typolink ' . $caseName, '', self::ts($typoScript), ['globalRequest' => true]);
            yield self::stdWrap('file typolink ' . $caseName . ' with text', 'Text', self::ts($typoScript), ['globalRequest' => true]);
        }
    }

    /**
     * typolink without pages in the database: URLs, emails, telephone numbers, anchors and the
     * link attributes.
     */
    private function linkCases(): \Generator
    {
        $spam = ['config' => "doctype = html5\nspamProtectEmailAddresses = 2\nspamProtectEmailAddresses_atSubst = (at)\nspamProtectEmailAddresses_lastDotSubst = (dot)"];
        $spamNegative = ['config' => "doctype = html5\nspamProtectEmailAddresses = -3"];
        $globalParams = ['config' => "doctype = html5\nATagParams = data-global=\"1\"\nextTarget = _top\nlinkSecurityRelValue = noopener"];
        $absolute = ['config' => "doctype = html5\nforceAbsoluteUrls = 1"];
        $cases = [
            'external' => ['Text', "typolink.parameter = https://typo3.org/"],
            'external without text' => ['', "typolink.parameter = https://typo3.org/path?a=1&b=2"],
            'external with target' => ['Text', "typolink.parameter = https://typo3.org/ _blank"],
            'external parts' => ['Text', "typolink.parameter = https://typo3.org/ _blank my-class \"The title\" &x=1 nofollow"],
            'external quoted parts' => ['Text', 'typolink.parameter = "https://typo3.org/" - "a b" "Title \\"quoted\\""'],
            'external target attribute' => ['Text', "typolink.parameter = https://typo3.org/\ntypolink.extTarget = _blank"],
            'external extTarget stdWrap' => ['Text', "typolink.parameter = https://typo3.org/\ntypolink.extTarget.wrap = x|y"],
            'external title' => ['Text', "typolink.parameter = https://typo3.org/\ntypolink.title = Title <&>"],
            'external ATagParams' => ['Text', "typolink.parameter = https://typo3.org/\ntypolink.ATagParams = class=\"a\" data-x='y' href=\"ignored\""],
            'external ATagParams global' => ['Text', "typolink.parameter = https://typo3.org/\ntypolink.ATagParams = class=\"local\"", $globalParams],
            'external rel noopener' => ['Text', "typolink.parameter = https://typo3.org/ _blank", $globalParams],
            'external returnLast url' => ['Text', "typolink.parameter = https://typo3.org/\ntypolink.returnLast = url"],
            'external returnLast target' => ['Text', "typolink.parameter = https://typo3.org/ _blank\ntypolink.returnLast = target"],
            'external wrap' => ['Text', "typolink.parameter = https://typo3.org/\ntypolink.wrap = <b>|</b>"],
            'external ATagBeforeWrap' => ['Text', "typolink.parameter = https://typo3.org/\ntypolink.wrap = <b>|</b>\ntypolink.ATagBeforeWrap = 1"],
            'external download' => ['Text', 'typolink.parameter = https://typo3.org/file.pdf - - - - - true'],
            'external download name' => ['Text', 'typolink.parameter = https://typo3.org/file.pdf - - - - - name.pdf'],
            'domain without scheme' => ['Text', "typolink.parameter = www.typo3.org"],
            // Paths go through ResourceFactory::retrieveFileOrFolderObject(): FAL.
            'relative path' => ['Text', "typolink.parameter = /some/path"],
            'relative path absolute' => ['Text', "typolink.parameter = /some/path\ntypolink.forceAbsoluteUrl = 1"],
            'relative path absolute scheme' => ['Text', "typolink.parameter = /some/path\ntypolink.forceAbsoluteUrl = 1\ntypolink.forceAbsoluteUrl.scheme = http"],
            'relative path global absolute' => ['Text', "typolink.parameter = /some/path", $absolute],
            'external absolute' => ['Text', "typolink.parameter = https://typo3.org/\ntypolink.forceAbsoluteUrl = 1\ntypolink.forceAbsoluteUrl.scheme = http"],
            'mailto' => ['', "typolink.parameter = mailto:info@example.com"],
            'mailto text' => ['Write us', "typolink.parameter = mailto:info@example.com"],
            'email without scheme' => ['', "typolink.parameter = info@example.com"],
            'mailto query' => ['', "typolink.parameter = mailto:info@example.com?subject=Hello%20World"],
            'mailto spam protection' => ['', "typolink.parameter = mailto:info@example.com", $spam],
            'mailto spam protection text' => ['Mail info@example.com now', "typolink.parameter = mailto:info@example.com", $spam],
            'mailto spam protection negative' => ['', "typolink.parameter = mailto:Info.Test@Example.com", $spamNegative],
            'telephone' => ['', "typolink.parameter = tel:+49 123 456"],
            'telephone text' => ['Call', "typolink.parameter = tel:+49123456"],
            'anchor id' => ['Top', "typolink.ATagParams = id=\"top\""],
            'anchor name' => ['Top', "typolink.ATagParams = name=\"top\""],
            'empty parameter' => ['Text', "typolink.parameter ="],
            'javascript' => ['Text', "typolink.parameter = javascript:alert(1)"],
            'data scheme' => ['Text', "typolink.parameter = data:text/html,x"],
            'page missing' => ['Text', "typolink.parameter = 42"],
            'page missing t3' => ['Text', "typolink.parameter = t3://page?uid=42"],
            'popup' => ['Open', "typolink.parameter = https://typo3.org/ 400x300"],
            'popup params' => ['Open', "typolink.parameter = https://typo3.org/ 400x300:resizable=1,target=win\ntypolink.JSwindow_params = status=0"],
            'parameter stdWrap' => ['Text', "typolink.parameter = https://typo3.org/ _blank\ntypolink.parameter.wrap = |#anchor"],
            'parameter field' => ['Text', "typolink.parameter.field = title"],
            'unknown handler' => ['Text', "typolink.parameter = t3://nope?uid=1"],
        ];
        foreach ($cases as $name => $definition) {
            $extra = [];
            if (!empty($definition[2])) {
                $extra['request'] = $definition[2];
            }
            if (!empty($definition[3])) {
                $extra['unsupported'] = true;
            }
            yield self::stdWrap('typolink ' . $name, $definition[0], self::ts($definition[1]), $extra);
        }
    }

    /**
     * parseFunc with the configuration of `lib.parseFunc` and `lib.parseFunc_RTE`, and its
     * options one by one; `htmlSanitize` and `HTMLparser`.
     */
    private function parseFuncCases(): \Generator
    {
        $texts = [
            'plain' => 'Plain text & more',
            'links' => 'Visit https://typo3.org/ or (http://example.org/a_b), mail mailto:info@example.com. Also www.example.com and https://example.org.',
            'tags' => '<p>Para <b>bold</b> <a href="https://typo3.org/" title="T" target="_blank">link</a> <a href="mailto:x@example.com">mail</a> <a href="t3://page?uid=42">page</a></p>',
            'rte' => "<h2>Head</h2>\n<p class=\"text-center\">Centered</p>\nLoose line\n<ul>\n<li>One</li>\n<li>Two</li>\n</ul>\n<table><tr><td>Cell</td><td><p>A</p><p>B</p></td></tr></table>\n<div class=\"box\"><p>In div</p></div>\n<pre>  code &lt;x&gt;</pre>",
            'unsafe' => '<p onclick="x()">Hi <script>alert(1)</script><img src="https://evil.example/x.png" alt="x"><a href="javascript:alert(1)">js</a><a href="https://www.example.com/ok">ok</a><span style="color:red">red</span><custom-tag>c</custom-tag></p>',
            'nested' => '<p>a <b>b <b>c</b></b> d</p><br><hr/>',
            'entities' => '<p>&amp; &lt;b&gt; &nbsp; &#8364; ä</p>',
            'empty' => '',
        ];
        $configurations = [
            'lib.parseFunc' => ['parseFunc = < lib.parseFunc', true],
            'lib.parseFunc_RTE' => ['parseFunc = < lib.parseFunc_RTE', true],
            'no sanitizer' => ["parseFunc = < lib.parseFunc_RTE\nparseFunc.htmlSanitize = 0", false],
            'makelinks keep' => ["parseFunc {\n makelinks = 1\n makelinks.http.keep = scheme,path,query\n makelinks.http.extTarget = _blank\n makelinks.mailto.keep = path\n htmlSanitize = 0\n}", false],
            'allowTags' => ["parseFunc {\n allowTags = b, p\n htmlSanitize = 0\n}", false],
            'denyTags' => ["parseFunc {\n denyTags = script, img\n htmlSanitize = 0\n}", false],
            'denyTags all' => ["parseFunc {\n denyTags = *\n allowTags = p\n htmlSanitize = 0\n}", false],
            'tags' => ["parseFunc {\n tags.b = TEXT\n tags.b.current = 1\n tags.b.wrap = [|]\n tags.b.stripNL = 1\n tags.a = TEXT\n tags.a.value = {parameters:href}|{parameters:allParams}\n tags.a.insertData = 1\n htmlSanitize = 0\n}", false],
            'breakout' => ["parseFunc {\n tags.b = TEXT\n tags.b.current = 1\n tags.b.wrap = <strong>|</strong>\n tags.b.breakoutTypoTagContent = 1\n nonTypoTagStdWrap.case = upper\n htmlSanitize = 0\n}", false],
            'short' => ["parseFunc {\n short.TYPO3 = <abbr>TYPO3</abbr>\n short.T3 = T-3\n short.a = A\n htmlSanitize = 0\n}", false],
            'plainTextStdWrap' => ["parseFunc {\n plainTextStdWrap.case = upper\n htmlSanitize = 0\n}", false],
            'nonTypoTagStdWrap encapsLines' => ["parseFunc {\n nonTypoTagStdWrap.encapsLines.encapsTagList = p,h2\n nonTypoTagStdWrap.encapsLines.nonWrappedTag = DIV\n htmlSanitize = 0\n}", false],
            'externalBlocks' => ["parseFunc {\n externalBlocks = ul, table, div\n externalBlocks.ul.stripNL = 1\n externalBlocks.ul.stdWrap.wrap = [ul|]\n externalBlocks.div.callRecursive = 1\n externalBlocks.div.callRecursive.tagStdWrap.HTMLparser = 1\n externalBlocks.div.callRecursive.tagStdWrap.HTMLparser.tags.div.fixAttrib.class.list = box, other\n externalBlocks.table.HTMLtableCells = 1\n externalBlocks.table.HTMLtableCells.default.callRecursive = 1\n externalBlocks.table.HTMLtableCells.addChr10BetweenParagraphs = 1\n externalBlocks.table.HTMLtableCells.2.stdWrap.wrap = (|)\n nonTypoTagStdWrap.wrap = {|}\n htmlSanitize = 0\n}", false],
            'externalBlocks alternativeWrap' => ["parseFunc {\n externalBlocks = div\n externalBlocks.div.callRecursive = 1\n externalBlocks.div.callRecursive.alternativeWrap = <section>|</section>\n htmlSanitize = 0\n}", false],
            'if' => ["parseFunc {\n if.isTrue = 0\n makelinks = 1\n htmlSanitize = 0\n}", false],
            'sanitizer preview' => ["parseFunc {\n tags.b = TEXT\n tags.b.current = 1\n htmlSanitize.build = preview\n}", false],
        ];
        foreach ($configurations as $label => [$typoScript, $all]) {
            foreach ($texts as $textName => $text) {
                if (!$all && !in_array($textName, ['links', 'tags', 'rte', 'nested', 'unsafe'], true)) {
                    continue;
                }
                yield self::stdWrap('parseFunc ' . $label . ' ' . $textName, $text, self::ts($typoScript));
            }
        }
        yield self::stdWrap('parseFunc without configuration', 'x', ['parseFunc' => '< lib.missing']);
        foreach ($texts as $textName => $text) {
            yield self::stdWrap('htmlSanitize ' . $textName, $text, ['htmlSanitize' => '1']);
            yield self::stdWrap('HTMLparser ' . $textName, $text, self::ts("HTMLparser = 1\nHTMLparser.keepNonMatchedTags = 1\nHTMLparser.htmlSpecialChars = 2"));
        }
        yield self::stdWrap('htmlSanitize build preview', $texts['tags'], self::ts("htmlSanitize = 1\nhtmlSanitize.build = preview"));
        yield self::stdWrap('htmlSanitize unknown build', $texts['tags'], self::ts("htmlSanitize = 1\nhtmlSanitize.build = unknown"));
        yield self::stdWrap('HTMLparser allowTags', $texts['nested'], self::ts("HTMLparser = 1\nHTMLparser.allowTags = b,p"));
        yield self::stdWrap('HTMLparser removeTags', $texts['tags'], self::ts("HTMLparser = 1\nHTMLparser.keepNonMatchedTags = 1\nHTMLparser.removeTags = a"));
    }

    private static function stdWrap(string $name, mixed $content, array $conf, array $extra = []): array
    {
        return ['name' => $name, 'call' => 'stdWrap', 'content' => $content, 'conf' => $conf] + $extra;
    }

    /**
     * Inputs harvested from the data providers of the upstream functional test.
     */
    private function upstreamCases(): \Generator
    {
        $simple = [
            'stdWrap_replacementDataProvider' => [1, 2],
            'stdWrap_substringDataProvider' => [1, 2],
            'stdWrap_brTagDataProvider' => [0, 2],
            'stdWrap_doubleBrTagDataProvider' => [1, 2],
            'stdWrap_hashDataProvider' => [1, 2],
            'stdWrap_htmlSpecialCharsDataProvider' => [1, 2],
            'stdWrap_ifBlankDataProvider' => [1, 2],
            'stdWrap_ifEmptyDataProvider' => [1, 2],
            'stdWrap_ifNullDataProvider' => [1, 2],
            'stdWrap_innerWrapDataProvider' => [1, 2],
            'stdWrap_innerWrap2DataProvider' => [1, 2],
            'stdWrap_noTrimWrapDataProvider' => [1, 2],
            'stdWrap_numberFormatDataProvider' => [1, 2],
            'stdWrap_outerWrapDataProvider' => [1, 2],
            'stdWrap_overrideDataProvider' => [1, 2],
            'stdWrap_prioriCalcDataProvider' => [1, 2],
            'stdWrap_strPadDataProvider' => [1, 2],
            'stdWrap_wrapDataProvider' => [1, 2],
            'stdWrap_wrap2DataProvider' => [1, 2],
            'stdWrap_wrap3DataProvider' => [1, 2],
            'stdWrap_roundDataProvider' => [1, 2],
            'stdWrap_csConvDataProvider' => [1, 2],
            'stdWrap_fieldRequiredDataProvider' => [1, 2],
        ];
        $booleans = ['stdWrap_roundDataProvider' => 'round', 'stdWrap_htmlSpecialCharsDataProvider' => 'htmlSpecialChars', 'stdWrap_prioriCalcDataProvider' => 'prioriCalc'];
        foreach ($simple as $provider => [$contentIndex, $confIndex]) {
            foreach (Upstream::$provider() as $label => $arguments) {
                $arguments = array_values($arguments);
                $content = $arguments[$contentIndex];
                if (isset($booleans[$provider])) {
                    $arguments[$confIndex] += [$booleans[$provider] => '1'];
                }
                $extra = [];
                if ($provider === 'stdWrap_fieldRequiredDataProvider') {
                    $extra['data'] = [
                        'null' => null, 'false' => false, 'empty' => '', 'whitespace' => "\t ", 'stringZero' => '0',
                        'stringZeroWithWhiteSpace' => "\t 0 \t", 'zero' => 0, 'string' => 'string', 'true' => true, 'one' => 1,
                    ];
                }
                yield self::stdWrap('upstream ' . $provider . ': ' . $label, is_scalar($content) || $content === null ? (string)$content : '', $arguments[$confIndex], $extra);
            }
        }
        $single = [
            'stdWrap_caseDataProvider' => static fn(array $a): array => [$a[0], ['case' => 'upper']],
            'stdWrap_encodeForJavaScriptValueDataProvider' => static fn(array $a): array => [$a[1], ['encodeForJavaScriptValue' => '1']],
            'stdWrap_expandListDataProvider' => static fn(array $a): array => [$a[1], ['expandList' => '1']],
            'stdWrap_insertDataProvider' => static fn(array $a): array => [$a[1], ['insertData' => '1']],
            'stdWrap_intvalDataProvider' => static fn(array $a): array => [is_scalar($a[1]) || $a[1] === null ? (string)$a[1] : '', ['intval' => '1']],
            'stdWrap_keywordsDataProvider' => static fn(array $a): array => [$a[1], ['keywords' => '1']],
            'stdWrap_rawUrlEncodeDataProvider' => static fn(array $a): array => [$a[1], ['rawUrlEncode' => '1']],
            'stdWrap_requiredDataProvider' => static fn(array $a): array => [is_scalar($a[1]) || $a[1] === null ? (string)$a[1] : '', ['required' => '1', 'wrap' => '[|]']],
            'stdWrap_trimDataProvider' => static fn(array $a): array => [is_scalar($a[1]) || $a[1] === null ? (string)$a[1] : '', ['trim' => '1']],
            'stdWrap_cropHTMLDataProvider' => static fn(array $a): array => [mb_convert_encoding($a[1], 'utf-8', 'iso-8859-1'), ['cropHTML' => $a[2]]],
            'stdWrap_wrapAlignDataProvider' => static fn(array $a): array => [$a[1], $a[2] === null ? [] : ['wrapAlign' => $a[2]]],
            'stdWrap_orderedStdWrapDataProvider' => static fn(array $a): array => ['someContent', $a[0]],
            'stdWrap_setCurrentDataProvider' => static fn(array $a): array => [$a[0], $a[1] + ['current' => '1']],
            'stdWrap_fieldDataProvider' => static fn(array $a): array => ['', ['field' => $a[1]]],
            'caseshiftDataProvider' => static fn(array $a): array => [$a[1], ['case' => $a[2]]],
        ];
        foreach ($single as $provider => $adapter) {
            foreach (Upstream::$provider() as $label => $arguments) {
                [$content, $conf] = $adapter(array_values($arguments));
                $extra = [];
                if ($provider === 'stdWrap_fieldDataProvider') {
                    $extra['data'] = [
                        'string1' => 'string 1', 'string2' => 'string 2', 'string3' => 'string 3', 'empty' => '',
                        'null' => null, 'false' => false, 'true' => true, 'zero' => 0, 'one' => 1,
                    ];
                }
                yield self::stdWrap('upstream ' . $provider . ': ' . $label, $content, $conf, $extra);
            }
        }
        foreach (Upstream::stdWrap_dateDataProvider() as $label => $arguments) {
            [, $content, $conf, $now] = array_values($arguments);
            yield self::stdWrap('upstream date: ' . $label, (string)$content, $conf, ['execTime' => $now]);
        }
        foreach (Upstream::stdWrap_strftimeDataProvider() as $label => $arguments) {
            [, $content, $conf, $now] = array_values($arguments);
            yield self::stdWrap('upstream strftime: ' . $label, (string)$content, $conf, ['execTime' => $now]);
        }
        foreach (Upstream::stdWrap_brDataProvider() as $label => $arguments) {
            [, $input, $doctype] = array_values($arguments);
            yield self::stdWrap('upstream br: ' . $label, $input, ['br' => '1'], ['request' => ['config' => 'doctype = ' . $doctype]]);
        }
        foreach (Upstream::stdWrap_prefixCommentDataProvider() as $label => $arguments) {
            [, $content, $conf, $disable] = array_values($arguments);
            yield self::stdWrap('upstream prefixComment: ' . $label, $content, $conf, ['request' => ['config' => 'disablePrefixComment = ' . (int)$disable]]);
        }
        foreach (Upstream::stdWrap_langDataProvider() as $label => $arguments) {
            [, $input, $conf, $language] = array_values($arguments);
            $id = ['de_DE' => 1, 'it_IT' => 4, 'en' => 0, 'fr_FR' => 5][$language];
            yield self::stdWrap('upstream lang: ' . $label, $input, $conf, ['request' => ['language' => $id]]);
        }
        foreach (Upstream::stdWrap_encapsLines_HTML5SelfClosingTagsDataProvider() as $label => $arguments) {
            [$tagName] = array_values($arguments);
            $conf = ['encapsLines.' => [
                'addAttributes.' => ['P.' => ['class' => 'bodytext', 'class.' => ['setOnly' => 'blank']]],
                'encapsTagList' => 'p,pre,h1,h2,h3,h4,h5,h6,hr,dt,li,a, b,span,' . $tagName,
            ]];
            yield self::stdWrap('upstream encapsLines self-closing: ' . $label, '<' . $tagName . ' id="myId" class="bodytext" />', $conf);
        }
        foreach (Upstream::stdWrap_stdWrapValueDataProvider() as $label => $arguments) {
            [$key, $configuration, $default] = array_values($arguments);
            yield ['name' => 'upstream stdWrapValue: ' . $label, 'call' => 'stdWrapValue', 'key' => $key, 'conf' => $configuration, 'default' => $default];
        }
        foreach (Upstream::calcAgeDataProvider() as $label => $arguments) {
            [, $seconds, $labels] = array_values($arguments);
            yield ['name' => 'upstream calcAge: ' . $label, 'call' => 'calcAge', 'seconds' => $seconds, 'labels' => $labels, 'execTime' => 1417392000];
        }
        foreach (Upstream::listNumDataProvider() as $label => $arguments) {
            [, $content, $listNum, $delimiter] = array_values($arguments);
            yield ['name' => 'upstream listNum: ' . $label, 'call' => 'listNum', 'content' => $content, 'listNum' => $listNum, 'delimiter' => $delimiter];
        }
        foreach (Upstream::checkIfDataProvider() as $label => $arguments) {
            [, $conf] = array_values($arguments);
            yield ['name' => 'upstream checkIf: ' . $label, 'call' => 'checkIf', 'conf' => $conf];
        }
        foreach (Upstream::checkIfReturnsExpectedValuesDataProvider() as $label => $arguments) {
            [$conf] = array_values($arguments);
            yield ['name' => 'upstream checkIfReturnsExpectedValues: ' . $label, 'call' => 'checkIf', 'conf' => $conf, 'data' => ['known' => 'somevalue']];
        }
        foreach (Upstream::getGlobalDataProvider() as $label => $arguments) {
            [, $key, , $source] = array_values($arguments);
            if ($source !== null) {
                yield ['name' => 'upstream getGlobal: ' . $label, 'call' => 'getGlobal', 'key' => $key, 'source' => $source];
            }
        }
        foreach (Upstream::mergeTSRefDataProvider() as $label => $arguments) {
            [$typoScript, $value, $override] = array_values($arguments);
            yield ['name' => 'upstream mergeTSRef: ' . $label, 'call' => 'mergeTSRef', 'object' => $value, 'conf' => $override, 'request' => ['setup' => $typoScript]];
        }
        foreach (Upstream::getDataWithTypeGpDataProvider() as $label => $arguments) {
            [$key] = array_values($arguments);
            yield ['name' => 'upstream gp: ' . $label, 'call' => 'getData', 'key' => 'gp:' . $key, 'request' => [
                'query' => ['onlyInGet' => 'GetValue', 'inGetAndPost' => 'ValueInGet'],
                'body' => ['onlyInPost' => 'PostValue', 'inGetAndPost' => 'ValueInPost'],
            ]];
        }
        yield self::stdWrap('upstream stdWrap prioriCalc wrap', '1+1', ['prioriCalc.' => ['wrap' => '|']]);
        yield self::stdWrap('upstream recursive config', 'Test', ['noTrimWrap' => '|| 123|', 'stdWrap.' => ['wrap' => '<b>|</b>']]);
        yield self::stdWrap('upstream recursive object only called once', 'Counter:', [
            'append' => 'TEXT',
            'append.' => ['data' => 'register:Counter'],
            'stdWrap.' => ['append' => 'LOAD_REGISTER', 'append.' => ['Counter.' => ['prioriCalc' => 'intval', 'cObject' => 'TEXT', 'cObject.' => ['data' => 'register:Counter', 'wrap' => '|+1']]]],
        ]);
        yield self::stdWrap('upstream split returns count', 'a,b,c,d,e', ['split.' => ['token' => ',', 'returnCount' => '1']]);
        yield self::stdWrap('upstream encapsLines', "Some <div>text</div>\n<p>Some text</p>", ['encapsLines.' => ['encapsTagList' => 'div, p', 'remapTag.' => ['P' => 'DIV']]]);
        yield self::stdWrap('upstream char', '', ['char' => '65']);
        yield self::stdWrap('upstream crop multibyte', 'Kasper Skårhøj implemented the original version of the crop function.', ['crop' => '20|...|1']);
        yield self::stdWrap('upstream stripHtml', '<html><p>Hello <span class="inline">inline tag<span>!</p><p>Hello!</p></html>', ['stripHtml' => '1']);
        yield self::stdWrap('upstream listNum', 'tem 1, item 2, item 3, item 4', ['listNum' => 'last - 1']);
        yield self::stdWrap('upstream preIfEmptyListNum', 'tem 1, item 2, item 3, item 4', ['preIfEmptyListNum' => 'last - 1']);
        yield self::stdWrap('upstream debug', '<p class="class"><br/></p>', ['debug' => '1']);
        yield self::stdWrap('upstream dataWrap', 'value', ['dataWrap' => '<div id="{field:uid}">|</div>']);
        yield self::stdWrap('upstream prepend', 'value', ['prepend' => 'TEXT', 'prepend.' => ['value' => 'Prepended ']]);
        yield self::stdWrap('upstream postCObject', 'value', ['postCObject' => 'TEXT', 'postCObject.' => ['value' => ' after']]);
        yield self::stdWrap('upstream setContentToCurrent', 'new current', ['setContentToCurrent' => '1']);
    }

    /**
     * Single stdWrap properties applied to a range of contents.
     */
    private function stdWrapGrid(): \Generator
    {
        $contents = [
            '', '0', ' ', 'Hello World', '  padded  ', 'äöü ÄÖÜ ß', '<p class="a">Tag &amp; text</p>', "line1\nline2\r\nline3\n\nline5",
            '12.5', '-3', '1e3', '1234567.891', 'a,b,c,last', '1+2*3', "tab\there", 'Ünïcödé — “quotes” ‘single’ \'x\' "y" & <z>', '1733400000',
            'ǆemal o\'neil 1st-class ŉ', '<b>bold</b> <i>it</i> <br /> text', '&nbsp;&auml;&#039;&#x41;&bogus;',
        ];
        $functions = [
            'trim = 1', 'intval = 1', 'round = 1', 'round.decimals = 2', "round = 1\nround.roundType = ceil", "round = 1\nround.roundType = floor", "round = 1\nround.decimals = -1",
            'numberFormat.decimals = 2', "numberFormat {\n decimals = 3\n dec_point = ,\n thousands_sep = .\n}",
            'case = upper', 'case = lower', 'case = capitalize', 'case = ucfirst', 'case = lcfirst', 'case = uppercamelcase', 'case = lowercamelcase', 'case = unknown',
            'htmlSpecialChars = 1', "htmlSpecialChars = 1\nhtmlSpecialChars.preserveEntities = 1", 'stripHtml = 1', 'rawUrlEncode = 1', 'encodeForJavaScriptValue = 1',
            'hash = md5', 'hash = sha1', 'hash = sha256', 'hash = sha512/256', 'hash = sha3-256', 'hash = crc32b', 'hash = adler32', 'hash = fnv1a64', 'hash = fnv132', 'hash = joaat', 'hash = nonexistent',
            'crop = 5', 'crop = 5|...', 'crop = 5|...|1', 'crop = -5|...', 'crop = -5|...|1', 'crop = 12|…|1', 'crop = 0|x',
            'cropHTML = 5|...', 'cropHTML = 10|...|1', 'cropHTML = -8|...', 'cropHTML = -12|...|1', 'cropHTML = 3',
            'substring = 2', 'substring = 2,3', 'substring = -3', 'substring = -3,2', 'substring = 0,-1',
            'listNum = 0', 'listNum = 1', 'listNum = last', 'listNum = last-1', 'listNum = 1+1', 'listNum = 99', "listNum = 1\nlistNum.splitChar = 32", 'preIfEmptyListNum = 2',
            "split {\n token = ,\n cObjNum = 1\n 1.current = 1\n 1.wrap = [|]\n}", "split {\n token = ,\n wrap = <li>|</li>||<li class=\"odd\">|</li>\n}", "split {\n token = ,\n returnCount = 1\n}",
            "split {\n token = ,\n returnKey = 1\n}", "split {\n token = ,\n max = 2\n wrap = (|)\n}", "split {\n token = ,\n min = 5\n wrap = <|>\n}", "split {\n token = l\n cObjNum = 1 |*| 2 |*| 1\n 1.current = 1\n 1.wrap = 1:|\n 2.current = 1\n 2.wrap = 2:|\n}",
            "replacement.10 {\n search = o\n replace = 0\n}", "replacement.10 {\n search = #(\\w)(\\w*)#u\n replace = \\2\\1\n useRegExp = 1\n}",
            "replacement.10 {\n search = e\n replace = 1||2||3\n useOptionSplitReplace = 1\n}", "replacement.10 {\n search = /(l)/i\n replace = [$1]||{\$1}\n useRegExp = 1\n useOptionSplitReplace = 1\n}",
            "replacement {\n 20.search = a\n 20.replace = b\n 10.search = b\n 10.replace = c\n}", "replacement.10 {\n search = \\\n replace = x\n useRegExp = 1\n}",
            'prioriCalc = 1', 'prioriCalc = intval', 'expandList = 1',
            'date = d.m.Y H:i', 'date = r', 'date = D, d M Y', 'date = U', 'date = c', "date = d.m.Y H:i:s T\ndate.GMT = 1", 'date = l jS \\of F Y h:i:s A', 'date = W o N z t L B g G h H a e I O P p T Z u v y',
            'strftime = %d.%m.%Y', 'strftime = %A %B %e %a %b %h', 'strftime = %j %U %W %V %G %g %C %u %w', 'strftime = %H:%M:%S %p %P %I %l %k', 'strftime = %D %F %R %T %s %z %Z %r',
            'strftime = %_d %-m %#H %_j', 'strftime = %% %%d %n %t', 'strftime = %Q', 'strftime = %c | %x | %X',
            'age = 1', 'age = " min| hrs| days| yrs"', 'age = " Minute| Minuten| Tage| Jahre| Minute| Stunde| Tag| Jahr"',
            'bytes = 1', 'bytes.labels = si', "bytes {\n labels = \" B| KB| MB| GB\"\n base = 1000\n}", 'bytes.decimals = 1',
            'doubleBrTag = <br><br>', 'br = 1', 'brTag = <br />', 'keywords = 1', 'insertData = 1',
            "encapsLines {\n encapsTagList = p,div\n remapTag.DIV = P\n nonWrappedTag = P\n innerStdWrap_all.ifBlank = &nbsp;\n}",
            "encapsLines {\n encapsTagList = p\n nonWrappedTag = DIV\n addAttributes.DIV.class = wrapped\n wrapNonWrappedLines = <span>|</span>\n}",
            "encapsLines {\n encapsTagList = p,b\n defaultAlign = center\n removeWrapping = 1\n}",
            'wrap = <b>|</b>', 'wrap = <b> | </b> | ignored', "wrap = [^]\nwrap.splitChar = ^", 'noTrimWrap = | before | after |', "noTrimWrap = ^ a ^ b ^\nnoTrimWrap.splitChar = ^",
            'innerWrap = <i>|</i>', 'innerWrap2 = <u>|</u>', 'outerWrap = <div>|</div>', 'wrap2 = (|)', 'wrap3 = {|}', 'dataWrap = <div id="c{field:uid}" title="{field:title}">|</div>', 'wrapAlign = center',
            "prepend = TEXT\nprepend.value = Pre-", "append = TEXT\nappend.field = title", "preCObject = TEXT\npreCObject.value = <pre>", "postCObject = TEXT\npostCObject.data = register:REG1",
            'required = 1', 'ifEmpty = empty!', 'ifBlank = blank!', 'ifNull = null!', 'override = over', 'override = " "', 'override.field = title',
            'fieldRequired = title', 'fieldRequired = empty', 'fieldRequired = zero',
            "setContentToCurrent = 1\nwrap = |-{current:1}\ninsertData = 1", "setCurrent = new\ncurrent = 1", 'current = 1', 'field = title', 'field = nav_title // title', 'field = missing', 'data = field:header',
            'stdWrap.wrap = [|]', "orderedStdWrap {\n 20.wrap = |b\n 10.wrap = a|\n}", 'prefixComment = 2 | Comment {field:uid}', 'debug = 1', 'debugFunc = 1', 'debugData = 1',
            "cObject = TEXT\ncObject.value = replaced", 'addPageCacheTags = tag_a, tag_b', "cache.key = oracle\ncache.tags = t1,t2\nwrap = [|]",
            'strPad.length = 10', "strPad {\n length = 10\n padWith = -=\n type = left\n}", "strPad {\n length = 11\n padWith = *\n type = both\n}",
            'lang.de = Deutsch', 'csConv = iso-8859-1', 'char = 65', "if.isTrue.data = field:title\nwrap = [|]", "if {\n value = 5\n isLessThan = 3\n}",
        ];
        foreach ($functions as $function) {
            foreach ($contents as $index => $content) {
                yield self::stdWrap('grid ' . $function . ' #' . $index, $content, self::ts($function));
            }
        }
        foreach ([
            ['2024-12-05', '1'], ['2024-12-05 12:34:56', '1'], ['@1733400000', '1'], ['tomorrow', '1'], ['', '1'], [' ', '1'],
            ['', '+1 day'], ['', '2024-12-05'], ['', 'yesterday'],
        ] as [$content, $value]) {
            yield self::stdWrap('strtotime = ' . $value . ' of "' . $content . '"', $content, ['strtotime' => $value]);
        }
        $unsupported = [
            'strtotime = 1', 'strtotime = + 2 weekdays', 'formattedDate = LONG',
        ];
        foreach ($unsupported as $function) {
            yield self::stdWrap('unsupported ' . $function, 'content', self::ts($function), ['unsupported' => true]);
        }
    }

    /**
     * Combinations of properties, nesting and stop conditions.
     */
    private function typoScriptCases(): \Generator
    {
        $cases = [
            'nested stdWrap on wrap' => ['x', "wrap = <b>|</b>\nwrap.wrap = <i>|</i>"],
            'nested ifEmpty skipped' => ['content', "ifEmpty.cObject = TEXT\nifEmpty.cObject.value = never\nifEmpty.cObject.wrap = |"],
            'nested ifEmpty used' => ['', "ifEmpty.cObject = TEXT\nifEmpty.cObject.value = fallback"],
            'nested ifBlank on zero' => ['0', "ifBlank.field = title"],
            'nested ifBlank used' => ['', "ifBlank.field = title"],
            'boolean via stdWrap false' => ['x', "trim.field = empty\nwrap = [|]"],
            'boolean via stdWrap true' => [' x ', "trim.field = title\nwrap = [|]"],
            'required stops' => ['', "required = 1\nwrap = [|]\nifEmpty = never"],
            'required passes' => ['x', "required = 1\nwrap = [|]"],
            'if stops' => ['x', "if.isTrue = 0\nwrap = [|]\nappend = TEXT\nappend.value = never"],
            'if negate' => ['x', "if.isTrue = 0\nif.negate = 1\nwrap = [|]"],
            'fieldRequired stops' => ['x', "fieldRequired = subheader\nwrap = [|]"],
            'inner stop does not stop outer' => ['x', "stdWrap.required = 1\nstdWrap.if.isTrue = 0\nwrap = [|]"],
            'field then ifEmpty' => ['', "field = empty\nifEmpty = fallback"],
            'field null then ifNull' => ['', "field = null\nifNull = was null"],
            'field null without ifNull' => ['', 'field = null'],
            'field int' => ['', "field = int\nwrap = <|>"],
            'field float' => ['', 'field = float'],
            'field float round' => ['', "field = float\nround = 1"],
            'field true' => ['', 'field = true'],
            'field false then ifEmpty' => ['', "field = false\nifEmpty = was false"],
            'field multi array' => ['', 'field = multi'],
            'intval then wrap' => ['12abc', "intval = 1\nwrap = <|>"],
            'round then numberFormat' => ['2.5', "round = 1\nnumberFormat.decimals = 2"],
            'round big float' => ['1e20', 'round = 1'],
            'round small float' => ['0.00001234', "round = 1\nround.decimals = 8"],
            'float string from prioriCalc' => ['10/3', 'prioriCalc = 1'],
            'prioriCalc parentheses' => ['(1+2)*(3+4)-5%3', 'prioriCalc = 1'],
            'prioriCalc division by zero' => ['5/0', 'prioriCalc = 1'],
            'prioriCalc power' => ['2^0.5', 'prioriCalc = 1'],
            'prioriCalc modulo fraction' => ['7%0.5', 'prioriCalc = 1'],
            'prioriCalc letters' => ['ABC+1', 'prioriCalc = 1'],
            'data register' => ['', 'data = register:REG1'],
            'data register int' => ['', "data = register:NUM\nwrap = |!"],
            'data level then intval' => ['', "data = level\nintval = 1\nwrap = L|"],
            'data with alternatives' => ['', 'data = field:empty // field:zero // field:title'],
            'data date' => ['', 'data = date:Y-m-d'],
            'setCurrent stdWrap' => ['x', "setCurrent.field = title\ncurrent = 1"],
            'setCurrent then dataWrap' => ['x', "setCurrent = cur\ndataWrap = {current}|{current:1}"],
            'cObject ignores content' => ['ignored', "cObject = TEXT\ncObject.current = 1"],
            'cObject unknown' => ['x', 'cObject = UNKNOWN'],
            'cObject empty name' => ['x', 'cObject.value = x'],
            'preUserFunc upper' => ['abc', "preUserFunc = " . self::USER . "upper\npreUserFunc.suffix = !"],
            'postUserFunc describe' => ['abc', "postUserFunc = " . self::USER . "describe\npostUserFunc.foo = bar"],
            'postUserFunc unknown' => ['abc', 'postUserFunc = Not\\Existing->method'],
            'postUserFunc integer' => ['abc', "postUserFunc = " . self::USER . "integer\nwrap = <|>"],
            'postUserFunc null' => ['abc', "postUserFunc = " . self::USER . "nothing\nifEmpty = empty"],
            'postUserFunc throws' => ['abc', "postUserFunc = " . self::USER . "fail"],
            'postUserFuncInt' => ['abc', "postUserFuncInt = " . self::USER . "upper"],
            'override then wrap' => ['x', "override.data = field:title\nwrap = [|]"],
            'override empty' => ['x', "override.field = empty"],
            'listNum with stdWrap' => ['a|b|c', "listNum.splitChar = |\nlistNum.stdWrap.wrap = |"],
            'listNum rand single' => ['only', 'listNum = rand'],
            'listNum splitChar zero' => ['a,b', "listNum = 1\nlistNum.splitChar = 0"],
            'listNum splitChar 10' => ["a\nb", "listNum = 1\nlistNum.splitChar = 10"],
            'listNum splitChar splits umlaut' => ['aäb', "listNum = 1\nlistNum.splitChar = 164"],
            'listNum splitChar broken item' => ['aäb', "listNum = 0\nlistNum.splitChar = 164"],
            'listNum division' => ['a,b,c,d,e', 'listNum = last/2'],
            'listNum times zero' => ['a,b,c', 'listNum = 2*0'],
            'listNum negative' => ['a,b,c', 'listNum = 0-1'],
            'split token stdWrap' => ['a-b-c', "split {\n token.char = 45\n cObjNum = 1\n 1.current = 1\n 1.wrap = <|>\n}"],
            'split empty token' => ['a,b', "split.token =\nsplit.wrap = x|x"],
            'split register SPLIT_COUNT' => ['a,b,c', "split {\n token = ,\n cObjNum = 1\n 1.cObject = TEXT\n 1.cObject.data = register:SPLIT_COUNT\n 1.cObject.wrap = |:\n}"],
            'split cObjNum without config' => ['a,b', "split {\n token = ,\n cObjNum = 3\n}"],
            'split returnKey negative' => ['a,b', "split {\n token = ,\n returnKey = -1\n}"],
            'split returnCount stdWrap' => ['a,b', "split {\n token = ,\n returnCount.field = zero\n}"],
            'split on empty' => ['', "split {\n token = ,\n returnCount = 1\n}"],
            'split with wrap key in split' => ['a,b', "split {\n token = ,\n wrap = [|]\n}\nwrap = {|}"],
            'replacement regex invalid' => ['abc', "replacement.10 {\n search = abc\n replace = x\n useRegExp = 1\n}"],
            'replacement regex e modifier' => ['abc', "replacement.10 {\n search = /b/e\n replace = x\n useRegExp = 1\n}"],
            'replacement regex backrefs' => ['2024-01-15', "replacement.10 {\n search = /(\\d+)-(\\d+)-(\\d+)/\n replace = $3.$2.$1 \${1}\n useRegExp = 1\n}"],
            'replacement search stdWrap' => ['Hello Title', "replacement.10 {\n search.field = title\n replace.data = field:uid\n}"],
            'replacement non numeric key' => ['abc', "replacement.foo {\n search = a\n replace = x\n}"],
            'replacement missing replace' => ['abc', "replacement.10.search = a"],
            'replacement unicode regex' => ['äöü', "replacement.10 {\n search = /./u\n replace = [$0]\n useRegExp = 1\n}"],
            'char from stdWrap' => ['x', "char.field = int\nchar.wrap = 4|"],
            'char zero' => ['x', 'char = 0'],
            'char non ascii' => ['x', 'char = 200'],
            'hash stdWrap' => ['x', "hash.field = CType\nhash.wrap = md|"],
            'date from field' => ['', "field = tstamp\ndate = d.m.Y"],
            'date empty format' => ['123', 'date ='],
            'date gmt only' => ['', 'date.GMT = 1'],
            'date negative timestamp' => ['-86400', 'date = Y-m-d H:i:s l'],
            'date leap year' => ['951782400', 'date = Y-m-d L t z W o'],
            'date week 53' => ['1609459200', 'date = Y-m-d W o N'],
            'date escaped trailing backslash' => ['0', 'date = Y\\'],
            'age future' => ['1733400060', 'age = 1'],
            'age exactly one' => ['1733313600', 'age = " min| hrs| days| yrs| min| hour| day| year"'],
            'age years' => ['946684800', 'age = 1'],
            'age labels stdWrap' => ['1733396400', "age = x\nage.wrap = | min| hrs| days| yrs"],
            'bytes large' => ['1099511627776', 'bytes = 1'],
            'bytes small' => ['500', 'bytes = 1'],
            'bytes 0.9 rule' => ['1000', 'bytes = 1'],
            'bytes negative' => ['-5', 'bytes = 1'],
            'bytes custom labels' => ['123456789', "bytes.labels = \" | K| M\"\nbytes.base = 1000"],
            'substring with multibyte' => ['Ärger über Öl', 'substring = 3,5'],
            'crop html entities kept' => ['&amp; &lt; text', 'crop = 6|…'],
            'cropHTML with entities' => ['<p>A &amp; B &auml; C &bogus; D</p>', 'cropHTML = 6|...'],
            'cropHTML from right with entities' => ['<p>Ärger &amp; Öl über Süßes</p>', 'cropHTML = -9|...|1'],
            'cropHTML nested tags' => ['<div><p>First <b>bold text</b> and <i>italic</i></p><p>Second</p></div>', 'cropHTML = 12|...|1'],
            'cropHTML comment and script' => ['<!-- comment --><script>var x = 1;</script><p>Text after script</p>', 'cropHTML = 8|...'],
            'cropHTML self closing' => ['Line<br />Next line here', 'cropHTML = 7|…'],
            'cropHTML link with dash' => ['<a href="#" -> link text that is long</a>', 'cropHTML = 5|...'],
            'cropHTML not cropped' => ['<p>Short</p>', 'cropHTML = 100|...'],
            'stripHtml comment' => ['a<!-- x -->b<?php echo 1; ?>c<![CDATA[d]]>e', 'stripHtml = 1'],
            'stripHtml quotes in tag' => ['<a title="x > y">link</a> after', 'stripHtml = 1'],
            'stripHtml less than' => ['1 < 2 and 3 > 2', 'stripHtml = 1'],
            'htmlSpecialChars double encode' => ['&amp; &lt; &copy; &apos; &#65; &#x1F600; &#9999999999; &;', 'htmlSpecialChars = 1'],
            'htmlSpecialChars preserve' => ['&amp; &lt; &copy; &apos; &#65; &#x1F600; &#9999999999; &; \'"', "htmlSpecialChars = 1\nhtmlSpecialChars.preserveEntities = 1"],
            'encodeForJavaScriptValue controls' => ["a\tb\\c/d\u{0001}e\u{2028}", 'encodeForJavaScriptValue = 1'],
            'doubleBrTag variants' => ["a\n\nb\r\n\r\nc\n \t\nd\n\n\n\ne", 'doubleBrTag = <br>'],
            'doubleBrTag with dollar' => ["a\n\nb", 'doubleBrTag = $0|\\1'],
            'br xhtml' => ["a\nb\r\nc\n\rd\re", 'br = 1', ['config' => 'doctype = xhtml_trans']],
            'brTag on crlf' => ["a\r\nb", 'brTag = |'],
            'encapsLines empty last line' => ["a\nb\n", "encapsLines.nonWrappedTag = P"],
            'encapsLines only newline' => ["\n", "encapsLines.nonWrappedTag = P"],
            'encapsLines remap and attributes' => ["<p class=\"x\">Para</p>\nPlain\n<div align=\"left\">Div</div>\n<br />\n<p />", "encapsLines {\n encapsTagList = p,div,br\n remapTag.DIV = SECTION\n nonWrappedTag = P\n addAttributes.P.class = bodytext\n addAttributes.P.class.setOnly = blank\n addAttributes.P.style = color:red\n addAttributes.P.style.setOnly = exists\n addAttributes.SECTION.data-x = y\n defaultAlign = right\n encapsLinesStdWrap.P.wrap = [|]\n}"],
            'encapsLines keepSingleTag' => ["<hr />\ntext", "encapsLines {\n encapsTagList = hr\n removeWrapping = 1\n removeWrapping.keepSingleTag = 1\n nonWrappedTag = P\n}"],
            'encapsLines mismatched tags' => ["<p>Open</div>\n<b>bold</b> tail", "encapsLines {\n encapsTagList = p,b\n nonWrappedTag = P\n}"],
            'encapsLines empty tag keeps previous content' => ["first line\n<p />", "encapsLines {\n encapsTagList = p\n nonWrappedTag = DIV\n}"],
            'insertData nested braces' => ['{field:title} {#quoted} {date:Y} {} {field:missing} trailing {', 'insertData = 1'],
            'insertData register and current' => ['{register:REG1}/{current:1}/{level:1}', 'insertData = 1'],
            'dataWrap without pipe' => ['x', 'dataWrap = {field:uid}'],
            'wrap zero' => ['x', 'wrap = 0'],
            'wrap empty splitChar' => ['x', "wrap = a|b\nwrap.splitChar ="],
            'noTrimWrap two parts' => ['x', 'noTrimWrap = |a|'],
            'noTrimWrap splitChar stdWrap' => ['x', "noTrimWrap = #[#]#\nnoTrimWrap.splitChar.char = 35"],
            'wrapAlign escaped' => ['x', 'wrapAlign = "left"'],
            'prepend append order' => ['x', "prepend = TEXT\nprepend.value = A\nappend = TEXT\nappend.value = B\nwrap = [|]\nwrap3 = {|}\nouterWrap = (|)"],
            'preCObject without object' => ['x', 'preCObject.value = x'],
            'innerWrap order' => ['x', "outerWrap = 4|4\nwrap3 = 3|3\nwrap2 = 2|2\nwrap = 1|1\ninnerWrap2 = i2|i2\ninnerWrap = i|i\nnoTrimWrap = | n | n |\ndataWrap = d|d"],
            'orderedStdWrap non numeric keys' => ['x', "orderedStdWrap {\n foo.wrap = f|\n 10.wrap = 1|\n}"],
            'prefixComment no pipe' => ['x', 'prefixComment = 3'],
            'prefixComment disabled' => ['x', 'prefixComment = 1|Comment', ['config' => 'disablePrefixComment = 1']],
            'lang de dependency' => ['orig', "lang.de = German\nlang.it = Italian"],
            'lang de_DE direct' => ['orig', "lang.de_DE = German direct\nlang.de = German"],
            'lang de-AT' => ['orig', 'lang.de = German', ['language' => 2]],
            'lang lb' => ['orig', 'lang.de = German', ['language' => 3]],
            'lang fr_CA typo3Language' => ['orig', "lang.fr = French\nlang.fr_CA = Canadian", ['language' => 5]],
            'lang pt_BR' => ['orig', 'lang.pt = Portuguese', ['language' => 6]],
            'lang english' => ['orig', 'lang.en = English', ['language' => 0]],
            'lang without language attribute' => ['orig', 'lang.en = English', ['language' => null]],
            'lang without site' => ['orig', 'lang.en = English', ['language' => null, 'site' => null]],
            'lang stdWrap keys' => ['orig', "lang.de = German\nlang.wrap = never"],
            'strPad zero length' => ['abc', "strPad.length = 0\nstrPad.padWith = x"],
            'strPad multibyte pad' => ['ab', "strPad {\n length = 7\n padWith = äöü\n type = both\n}"],
            'strPad null content' => ['', "field = null\nstrPad.length = 3"],
            'strPad type stdWrap' => ['ab', "strPad {\n length = 5\n type = x\n type.wrap = l|eft\n}"],
            'crop null content' => ['', "field = null\ncrop = 3"],
            'encodeForJavaScriptValue null' => ['', "field = null\nencodeForJavaScriptValue = 1"],
            'prioriCalc null' => ['', "field = null\nprioriCalc = 1"],
            'cache key evaluated' => ['x', "cache.key.cObject = LOAD_REGISTER\ncache.key.cObject.CACHE = loaded\nappend = TEXT\nappend.data = register:CACHE"],
            'cache tags collected' => ['x', "cache {\n key = k\n tags = a, b,,c\n lifetime = unlimited\n}"],
            'cache without key' => ['x', "cache.tags = a\nwrap = [|]"],
            'addPageCacheTags stdWrap' => ['x', "addPageCacheTags = t1\naddPageCacheTags.wrap = |,t2"],
            'csConv utf-8' => ['äöü', 'csConv = UTF-8'],
            'csConv invalid' => ['x', 'csConv = no-such-charset', [], true],
            'strftime charset' => ['', "strftime = %d\nstrftime.charset = utf-8"],
            'HTMLparser off' => ['x', "HTMLparser = 0\nHTMLparser.foo = 1"],
            'HTMLparser without config' => ['x', 'HTMLparser = 1'],
            'hash on int content' => ['', "field = int\nhash = md5"],
            'debugFunc array' => ['x', "debugFunc = 2\nwrap = [|]"],
            'setContentToCurrent nested' => ['x', "setContentToCurrent.wrap = 1\nwrap = |{current}\ninsertData = 1"],
            'event conversion of int' => ['', "data = level\npreUserFunc = " . self::USER . "describe"],
            'numRows stdWrap disabled' => ['x', 'numRows = 1'],
            'numRows without records' => ['x', "numRows {\n table = tt_content\n select.pidInList = 1\n}"],
            'unknown property' => ['x', 'notAStdWrapFunction = 1'],
            'stdWrap of stdWrap' => ['x', "stdWrap.stdWrap.wrap = (|)\nstdWrap.wrap = [|]"],
            'stdWrap disabled for cObject' => ['x', "cObject = TEXT\ncObject.value = v\ncObject.wrap = never_nested|"],
            'if with stdWrap keys' => ['x', "if.isTrue = 1\nif.wrap = ignored"],
            'listNum last with spaces' => ['a, b, c', 'listNum = LAST'],
            'ifEmpty with zero string' => ['0', 'ifEmpty = was empty'],
            'ifEmpty with spaces only' => ['   ', 'ifEmpty = was empty'],
            'ifBlank with spaces only' => ['   ', 'ifBlank = was blank'],
            'override with zero' => ['x', 'override = 0'],
            'trim with nbsp' => ["\u{00A0}x\u{00A0}", 'trim = 1'],
            'case on tags' => ['<P CLASS="x">MiXeD</P>', 'case = lower'],
            'case capitalize tags' => ['<p>hello world</p> <b>bold word</b>', 'case = capitalize'],
            'keywords multi' => ["a, b;c\nd ,e", 'keywords = 1'],
            'expandList ranges' => ['1-3,5,a-c,9-7,x', 'expandList = 1'],
            'expandList big range' => ['1-1500', 'expandList = 1'],
            'rawUrlEncode reserved' => ['a b&c=d/e?f#g~h', 'rawUrlEncode = 1'],
            'numberFormat negative rounding' => ['-0.004', 'numberFormat.decimals = 2'],
            'numberFormat stdWrap decimals' => ['3.14159', "numberFormat.decimals.field = int\nnumberFormat.dec_point.wrap = ,|"],
            'numberFormat huge' => ['123456789012345678901234567890', 'numberFormat.decimals = 2'],
            'round half' => ['2.5', 'round = 1'],
            'round negative half' => ['-2.5', 'round = 1'],
            'round precision' => ['1.955', "round = 1\nround.decimals = 2"],
            'intval overflow' => ['99999999999999999999', 'intval = 1'],
            'intval exponent' => ['1.5e3', 'intval = 1'],
            'char negative' => ['x', 'char = -191'],
        ];
        foreach ($cases as $name => $definition) {
            [$content, $typoScript] = $definition;
            $extra = [];
            if (!empty($definition[2])) {
                $extra['request'] = $definition[2];
            }
            if (!empty($definition[3])) {
                $extra['unsupported'] = true;
            }
            yield self::stdWrap('ts ' . $name, $content, self::ts($typoScript), $extra);
        }
    }

    private function contentObjectCases(): \Generator
    {
        $cases = [
            'TEXT value' => ['TEXT', 'value = Hello'],
            'TEXT value stdWrap' => ['TEXT', "value = Hello\nvalue.wrap = <b>|</b>\nwrap = <p>|</p>"],
            'TEXT field' => ['TEXT', 'field = header'],
            'TEXT empty conf' => ['TEXT', ''],
            'TEXT only value.' => ['TEXT', 'value.field = title'],
            'TEXT value. returns null' => ['TEXT', "value.field = null\nwrap = [|]"],
            'TEXT null result' => ['TEXT', 'field = null'],
            'TEXT current' => ['TEXT', 'current = 1'],
            'TEXT data page' => ['TEXT', 'data = page:title'],
            'TEXT with if false' => ['TEXT', "value = x\nif.isTrue = 0"],
            'TEXT cache conf' => ['TEXT', "value = cached\ncache.key = k\ncache.tags = x,y"],
            'TEXT with spaces in name' => ['  TEXT  ', 'value = trimmed'],
            'COA basic' => ['COA', "10 = TEXT\n10.value = A\n20 = TEXT\n20.value = B\nwrap = <div>|</div>"],
            'COA order and zero' => ['COA', "30 = TEXT\n30.value = C\n0 = TEXT\n0.value = zero\n-5 = TEXT\n-5.value = minus\n10 = TEXT\n10.value = A\n010 = TEXT\n010.value = padded"],
            'COA if false' => ['COA', "10 = TEXT\n10.value = A\nif.isFalse = 1"],
            'COA stdWrap' => ['COA', "10 = TEXT\n10.value = A\nstdWrap.wrap = [|]\nstdWrap.required = 1"],
            'COA wrap stdWrap' => ['COA', "10 = TEXT\n10.value = A\nwrap.field = title\nwrap.wrap = <|>"],
            'COA empty' => ['COA', ''],
            'COA only if' => ['COA', 'if.isTrue = 1'],
            'COA unknown children' => ['COA', "10 = FOO\n20 = TEXT\n20.value = ok\n30 = < lib.text"],
            'COA nested' => ['COA', "10 = COA\n10.10 = TEXT\n10.10.value = inner\n10.wrap = (|)\n20 = TEXT\n20.value = outer"],
            'COA_INT' => ['COA_INT', "10 = TEXT\n10.value = A"],
            'COA_INT empty' => ['COA_INT', ''],
            'CASE key field' => ['CASE', "key.field = CType\ndefault = TEXT\ndefault.value = default\ntext = TEXT\ntext.value = text type\nstdWrap.wrap = [|]"],
            'CASE default' => ['CASE', "key = unknown\ndefault = TEXT\ndefault.value = fallback"],
            'CASE no default' => ['CASE', 'key = unknown'],
            'CASE empty value key' => ['CASE', "key = empty\nempty =\ndefault = TEXT\ndefault.value = d"],
            'CASE setCurrent' => ['CASE', "setCurrent = cur\nkey = a\na = TEXT\na.current = 1"],
            'CASE if' => ['CASE', "if.isTrue = 0\nkey = a\na = TEXT\na.value = x"],
            'CASE key null' => ['CASE', "key.field = null\ndefault = TEXT\ndefault.value = d"],
            'CASE key array' => ['CASE', "key = a.\na.foo = 1"],
            'LOAD_REGISTER and read' => ['COA', "10 = LOAD_REGISTER\n10.foo = bar\n10.baz.field = title\n10.both = x\n10.both.wrap = (|)\n20 = TEXT\n20.data = register:foo\n20.wrap = |/{register:baz}/{register:both}\n20.insertData = 1\n30 = RESTORE_REGISTER\n40 = TEXT\n40.data = register:foo\n40.ifEmpty = restored"],
            'LOAD_REGISTER null value' => ['LOAD_REGISTER', 'foo.field = null'],
            'LOAD_REGISTER keeps' => ['LOAD_REGISTER', "NEW = 1\nREG1 = overridden"],
            'LOAD_REGISTER numeric key' => ['LOAD_REGISTER', "10 = ten\n10.wrap = [|]"],
            'RESTORE_REGISTER on base' => ['COA', "10 = RESTORE_REGISTER\n20 = RESTORE_REGISTER\n30 = TEXT\n30.data = register:REG1\n30.ifEmpty = empty"],
            'USER upper' => ['USER', "userFunc = " . self::USER . "upper\nsuffix = ?\nstdWrap.wrap = [|]"],
            'USER describe' => ['USER', "userFunc = " . self::USER . "describe\nfoo = 1"],
            'USER empty' => ['USER', ''],
            'USER unknown function' => ['USER', 'userFunc = unknown_function'],
            'USER without userFunc' => ['USER', 'foo = 1'],
            'USER to USER_INT' => ['USER', "userFunc = " . self::USER . "toUserInt\nstdWrap.wrap = never"],
            'USER throws' => ['USER', "userFunc = " . self::USER . "fail"],
            'USER throws with handler' => ['USER', "userFunc = " . self::USER . "fail\nexceptionHandler = 1\nexceptionHandler.errorMessage = Error {requestId}"],
            'USER throws ignored code' => ['USER', "userFunc = " . self::USER . "fail\nexceptionHandler = 1\nexceptionHandler.ignoreCodes.10 = 1733500001"],
            'USER throws handler disabled' => ['USER', "userFunc = " . self::USER . "fail\nexceptionHandler = 0"],
            'USER integer' => ['USER', "userFunc = " . self::USER . "integer"],
            'USER_INT' => ['USER_INT', "userFunc = " . self::USER . "upper"],
            'reference text' => ['< lib.text', 'wrap = (|)'],
            'reference chain' => ['< lib.chain', ''],
            'reference ref node' => ['< lib.reference', ''],
            'reference missing' => ['< lib.missing', 'value = x'],
            'reference escaped dot' => ['< lib.escaped\\.dot', ''],
            'reference coa' => ['< lib.coa', "20.wrap = <b>|</b>"],
            'reference plugin value' => ['< plugin.tx_oracle', ''],
            'CONTENT without records' => ['CONTENT', "table = tt_content"],
            'unsupported IMAGE' => ['IMAGE', "file = foo.jpg"],
            'HMENU without pages' => ['HMENU', "1 = TMENU"],
            'FLUIDTEMPLATE missing file' => ['FLUIDTEMPLATE', "file = foo.html"],
            'unknown object' => ['NOPE', 'value = x'],
            'empty object name' => ['', 'value = x'],
            'TEXT TypeError handled globally' => ['TEXT', "field = null\nstrPad.length = 2", false, ['config' => "contentObjectExceptionHandler = 1\ncontentObjectExceptionHandler.errorMessage = Handled: {requestId}"]],
        ];
        foreach ($cases as $name => $definition) {
            $extra = [];
            if (!empty($definition[2])) {
                $extra['unsupported'] = true;
            }
            if (!empty($definition[3])) {
                $extra['request'] = $definition[3];
            }
            yield ['name' => 'cObject ' . $name, 'call' => 'cObjGetSingle', 'object' => $definition[0], 'conf' => self::ts($definition[1])] + $extra;
        }
        yield ['name' => 'cObject reference without setup', 'call' => 'cObjGetSingle', 'object' => '< lib.text', 'conf' => [], 'request' => ['setup' => '']];
    }

    private function getDataCases(): \Generator
    {
        $keys = [
            'field:header', 'field:missing', 'field:zero', 'field:int', 'field:null', 'field:float', 'field:true', 'field:false', 'field:multi|level1|level2',
            'field:multi|level1', 'field:multi|missing|x', 'field:header|x', 'field : header', 'FIELD:header', 'field:', 'field',
            'field:empty // field:zero // field:header', 'field:zero // field:header', 'field:missing//field:title', 'field:empty // date', '  // field:title',
            'current', 'current:1', 'CURRENT', 'register:REG1', 'register:NUM', 'register:BOOL', 'register:FLOAT', 'register:missing', 'register:SYS_LASTCHANGED', 'register:ZERO // field:title',
            'parameters:color', 'global:RUST_ORACLE|string', 'global:RUST_ORACLE|nested|deep', 'global:RUST_ORACLE|nested', 'global:RUST_ORACLE|int', 'global:RUST_ORACLE|list|1', 'global:MISSING',
            'getenv:RUST_ORACLE_ENV', 'getenv:RUST_ORACLE_MISSING',
            'getIndpEnv:HTTP_HOST', 'getIndpEnv:TYPO3_HOST_ONLY', 'getIndpEnv:TYPO3_PORT', 'getIndpEnv:PATH_INFO', 'getIndpEnv:QUERY_STRING', 'getIndpEnv:REQUEST_URI',
            'getIndpEnv:HTTP_REFERER', 'getIndpEnv:TYPO3_REQUEST_HOST', 'getIndpEnv:TYPO3_REQUEST_URL', 'getIndpEnv:TYPO3_REQUEST_SCRIPT', 'getIndpEnv:TYPO3_REQUEST_DIR',
            'getIndpEnv:TYPO3_SITE_URL', 'getIndpEnv:TYPO3_SITE_SCRIPT', 'getIndpEnv:TYPO3_SSL', 'getIndpEnv:TYPO3_REV_PROXY', 'getIndpEnv:SCRIPT_NAME', 'getIndpEnv:TYPO3_DOCUMENT_ROOT',
            'getIndpEnv:SCRIPT_FILENAME', 'getIndpEnv:REMOTE_ADDR', 'getIndpEnv:REMOTE_HOST', 'getIndpEnv:HTTP_USER_AGENT', 'getIndpEnv:HTTP_ACCEPT_LANGUAGE', 'getIndpEnv:UNKNOWN',
            'level', 'level:1', 'leveltitle:0', 'leveltitle:1', 'leveltitle:-1', 'leveltitle:-1,slide', 'leveltitle:5', 'leveltitle:-9', 'levelmedia:-1', 'levelmedia:-1,slide', 'levelmedia:-1, SLIDE',
            'leveluid:0', 'leveluid:-1', 'leveluid:-2', 'levelfield:-1,nav_title', 'levelfield:-1,abstract,slide', 'levelfield:-2,abstract,slide', 'levelfield:1,missing', 'levelfield:-1,uid',
            'fullrootline:0,title', 'fullrootline:-1,title', 'fullrootline:-1,media,slide', 'fullrootline:-2,uid', 'fullrootline:-4,title', 'fullrootline:2,abstract,slide',
            'date', 'date:Y-m-d H:i:s', 'date:0', 'date:U', 'page:title', 'page:uid', 'page:missing', 'page:nav_title', 'pagelayout',
            'tsfe:id', 'TSFE:contentPid', 'tsfe:page|title', 'tsfe:page|missing', 'tsfe:rootLine|1|title', 'tsfe:config|rootLine|0|uid', 'tsfe:unknown', 'tsfe:',
            'cobj:parentRecordNumber', 'cobj:other', 'db:', 'db:pages', 'db:pages:1:title', 'debug:other',
            'context:workspace:id', 'context:workspace:isLive', 'context:frontend.user:groupIds', 'context:frontend.user:isLoggedIn', 'context:frontend.user:foozball',
            'context:date:timestamp', 'context:date:iso', 'context:date:full', 'context:language:id', 'context:language:fallbackChain', 'context:visibility:includeHiddenContent',
            'context:missing:property', 'context:workspace',
            'site:identifier', 'site:base', 'site:rootPageId', 'site:websiteTitle', 'site:custom.config.nested', 'site:custom.list.1', 'site:custom', 'site:custom.missing', 'site:languages.1.title',
            'siteLanguage:navigationTitle', 'siteLanguage:title', 'siteLanguage:twoLetterIsoCode', 'siteLanguage:locale', 'siteLanguage:locale:languageCode', 'siteLanguage:locale:countryCode',
            'siteLanguage:locale:full', 'siteLanguage:hreflang', 'siteLanguage:flag', 'siteLanguage:languageId', 'siteLanguage:base', 'siteLanguage:typo3Language', 'siteLanguage:enabled',
            'siteLanguage:fallbackLanguageIds', 'siteLanguage:missing',
            'siteSettings:oracle.setting', 'siteSettings:oracle.number', 'siteSettings:flat', 'siteSettings:missing',
            'applicationContext', 'gp:foo', 'gp:nested|a', 'gp:nested|c', 'gp:both', 'gp:posted', 'gp:missing', 'gp:nested',
            'flexform:missing:foo', 'flexform:flex:settings.foo', 'unknowntype:x',
            'debug:rootLine', 'debug:fullRootLine', 'debug:data', 'debug:page', 'debug:other',
        ];
        foreach ($keys as $key) {
            yield ['name' => 'getData ' . $key, 'call' => 'getData', 'key' => $key];
        }
        yield ['name' => 'getData field from page record', 'call' => 'getData', 'key' => 'field:title', 'pageRecord' => true];
        yield ['name' => 'getData page record nav_title', 'call' => 'getData', 'key' => 'field:nav_title // field:title', 'pageRecord' => true];
        yield ['name' => 'getData pagelayout none', 'call' => 'getData', 'key' => 'pagelayout', 'request' => ['pageRecord' => 5]];
        yield ['name' => 'getData pagelayout direct', 'call' => 'getData', 'key' => 'pagelayout', 'request' => ['pageRecord' => 3]];
        yield ['name' => 'getData level on root', 'call' => 'getData', 'key' => 'level', 'request' => ['pageRecord' => 2]];
        yield ['name' => 'getData sitelanguage default', 'call' => 'getData', 'key' => 'siteLanguage:title', 'request' => ['language' => null]];
        yield ['name' => 'getData site missing', 'call' => 'getData', 'key' => 'site:identifier', 'request' => ['site' => null, 'language' => null]];
        $indpEnv = [
            'HTTP_HOST', 'TYPO3_HOST_ONLY', 'TYPO3_PORT', 'PATH_INFO', 'QUERY_STRING', 'REQUEST_URI', 'HTTP_REFERER', 'TYPO3_REQUEST_HOST',
            'TYPO3_REQUEST_URL', 'TYPO3_REQUEST_SCRIPT', 'TYPO3_REQUEST_DIR', 'TYPO3_SITE_URL', 'TYPO3_SITE_SCRIPT', 'TYPO3_SSL', 'TYPO3_REV_PROXY',
            'SCRIPT_NAME', 'TYPO3_DOCUMENT_ROOT', 'SCRIPT_FILENAME', 'REMOTE_ADDR', 'REMOTE_HOST', 'HTTP_USER_AGENT', 'HTTP_ACCEPT_LANGUAGE',
        ];
        $servers = [
            'plain http with port' => [['HTTP_HOST' => 'example.org:8080', 'HTTPS' => 'off', 'REQUEST_URI' => '/sub/dir/page?x=1', 'QUERY_STRING' => 'x=1', 'SCRIPT_NAME' => '/sub/dir/index.php', 'REMOTE_ADDR' => '198.51.100.7', 'PATH_INFO' => '/extra', 'REMOTE_HOST' => 'client.example'], []],
            'no request uri' => [['HTTP_HOST' => 'example.org', 'QUERY_STRING' => 'a=b', 'SCRIPT_NAME' => '/index.php', 'REMOTE_ADDR' => '198.51.100.7', 'SSL_SESSION_ID' => 'x'], []],
            'reverse proxy first' => [[
                'HTTP_HOST' => 'internal:8443', 'REMOTE_ADDR' => '10.1.2.3', 'HTTP_X_FORWARDED_HOST' => 'www.public.example, cdn.example', 'HTTP_X_FORWARDED_FOR' => '203.0.113.5, 10.0.0.2',
                'HTTP_X_FORWARDED_PROTO' => 'https', 'REQUEST_URI' => '/page', 'SCRIPT_NAME' => '/index.php',
            ], ['reverseProxyIP' => '10.0.0.0/8, 192.168.*.*', 'reverseProxyHeaderMultiValue' => 'first', 'reverseProxyPrefix' => '/prefix']],
            'reverse proxy last ssl' => [[
                'HTTP_HOST' => 'internal', 'REMOTE_ADDR' => '192.168.4.4', 'HTTP_X_FORWARDED_HOST' => 'a.example, b.example', 'HTTP_X_FORWARDED_FOR' => '203.0.113.5, 2001:db8::9',
                'REQUEST_URI' => '/page', 'SCRIPT_NAME' => '/sub/index.php',
            ], ['reverseProxyIP' => '192.168.*.*', 'reverseProxyHeaderMultiValue' => 'last', 'reverseProxySSL' => '*', 'reverseProxyPrefixSSL' => '/ssl', 'reverseProxyPrefix' => '/plain']],
            'reverse proxy not matching' => [['HTTP_HOST' => 'host', 'REMOTE_ADDR' => '172.16.0.1', 'HTTP_X_FORWARDED_HOST' => 'evil.example', 'REQUEST_URI' => '/', 'SCRIPT_NAME' => '/index.php'], ['reverseProxyIP' => '10.0.0.1', 'reverseProxyHeaderMultiValue' => 'first']],
            'ipv6 proxy' => [['HTTP_HOST' => '[2001:db8::1]:8080', 'REMOTE_ADDR' => '2001:db8::abcd', 'HTTP_X_FORWARDED_FOR' => 'invalid-ip', 'REQUEST_URI' => '/x', 'SCRIPT_NAME' => '/index.php'], ['reverseProxyIP' => '2001:db8::/32', 'reverseProxyHeaderMultiValue' => 'first']],
            'encoded script name' => [['HTTP_HOST' => 'example.org', 'REQUEST_URI' => '/my dir/ä.php', 'SCRIPT_NAME' => '/my dir/ä.php', 'REMOTE_ADDR' => '127.0.0.1'], []],
        ];
        foreach ($servers as $label => [$server, $proxy]) {
            foreach ($indpEnv as $key) {
                yield ['name' => 'getData getIndpEnv ' . $label . ' ' . $key, 'call' => 'getData', 'key' => 'getIndpEnv:' . $key, 'request' => ['server' => $server, 'proxy' => $proxy]];
            }
        }
        $flexForms = [
            'regular' => <<<'XML'
                <?xml version="1.0" encoding="utf-8" standalone="yes" ?>
                <T3FlexForms>
                    <data>
                        <sheet index="sDEF">
                            <language index="lDEF">
                                <field index="settings.title"><value index="vDEF">Hello &amp; welcome &#8364; &#x41;</value></field>
                                <field index="settings.count"><value index="vDEF">3</value></field>
                                <field index="settings.deep.nested.key"><value index="vDEF">three levels</value></field>
                                <field index="plain"><value index="vDEF"><![CDATA[<b>raw</b>]]></value></field>
                                <field index="empty"><value index="vDEF"></value></field>
                                <field index="spaces"><value index="vDEF">   </value></field>
                                <field index="typed"><value index="vDEF" type="integer">42</value></field>
                            </language>
                        </sheet>
                        <sheet index="sOther">
                            <language index="lDEF">
                                <field index="settings.other"><value index="vDEF">from other sheet</value></field>
                                <field index="section">
                                    <el index="el">
                                        <field index="1">
                                            <container index="item">
                                                <el index="el">
                                                    <field index="header"><value index="vDEF">Item one</value></field>
                                                    <field index="a.b.c"><value index="vDEF">walk keeps second part</value></field>
                                                    <field index="_hidden"><value index="vDEF">skipped</value></field>
                                                </el>
                                            </container>
                                        </field>
                                    </el>
                                </field>
                            </language>
                        </sheet>
                    </data>
                </T3FlexForms>
                XML,
            'numeric tags' => '<T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><n5><value index="vDEF">five</value></n5><list><n0>zero</n0><n1>one</n1></list></language></sheet></data></T3FlexForms>',
            'broken' => '<T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><field index="a"><value index="vDEF">x</value></field>',
            'no data' => '<T3FlexForms><other>1</other></T3FlexForms>',
            'leaf root' => '<T3FlexForms>text</T3FlexForms>',
        ];
        $flexKeys = [
            'flex:settings.title', 'flex:settings.count', 'flex:settings.deep.nested.key', 'flex:settings.deep', 'flex:settings', 'flex:plain', 'flex:empty // flex:spaces',
            'flex:typed', 'flex:settings.other', 'flex:section.1.item.header', 'flex:section.1.item.a.b.b', 'flex:section.1.item._hidden', 'flex:5', 'flex:list.1', 'flex:missing',
            'missing:settings.title', 'zero:settings', 'flex', 'flex:a:b',
        ];
        foreach ($flexForms as $label => $xml) {
            foreach ($flexKeys as $key) {
                yield ['name' => 'getData flexform ' . $label . ' ' . $key, 'call' => 'getData', 'key' => 'flexform:' . $key, 'data' => ['flex' => $xml, 'zero' => '0']];
            }
        }
        yield self::stdWrap('ts flexform in stdWrap', '', ['data' => 'flexform:flex:settings.title', 'wrap' => '<h1>|</h1>'], ['data' => ['flex' => $flexForms['regular']]]);
        yield self::stdWrap('ts debug twice', '', ['data' => 'debug:page', 'append' => 'TEXT', 'append.' => ['data' => 'debug:page']]);
        yield ['name' => 'getData debug data with nesting', 'call' => 'getData', 'key' => 'debug:data', 'data' => [
            'long' => str_repeat('äbc&<x> ', 300), 'empty' => '', 'nested' => ['a' => ['b' => ['c' => ['d' => ['e' => ['f' => ['g' => ['h' => 'deep']]]]]]], 'list' => [1, 2.5, -0.0, 1e20]],
            'bools' => [true, false, null], 'emptyArray' => [], 'one' => ['x'],
        ]];
        foreach (['path:EXT:frontend/Resources/Public/Icons/Extension.svg', 'path:foo.css', 'asset:foo.css', 'request:routing'] as $key) {
            yield ['name' => 'getData ' . $key, 'call' => 'getData', 'key' => $key];
        }
        foreach (['file:current:uid', 'session:foo', 'LLL:EXT:core/foo.xlf:bar', 'debug:register', 'tsfe:fe_user|uid'] as $key) {
            yield ['name' => 'getData unsupported ' . $key, 'call' => 'getData', 'key' => $key, 'unsupported' => $key !== 'file:current:uid'];
        }
    }

    private function checkIfCases(): \Generator
    {
        $cases = [
            'empty' => '',
            'directReturn true' => 'directReturn = 1',
            'directReturn false' => "directReturn = 0\nisTrue = 1",
            'isTrue' => 'isTrue = 1', 'isTrue zero' => 'isTrue = 0', 'isTrue space' => 'isTrue = " "', 'isTrue field' => 'isTrue.field = title',
            'isFalse' => 'isFalse = 0', 'isFalse set' => 'isFalse = x',
            'isNull null' => 'isNull.field = null', 'isNull value' => 'isNull.field = title',
            'isPositive' => 'isPositive = 3', 'isPositive negative' => 'isPositive = 1-3', 'isPositive calc' => 'isPositive = 2*3-5',
            'value greater' => "value = 10\nisGreaterThan = 9", 'value greater false' => "value = 10\nisGreaterThan = 11",
            'value greater strings' => "value = abc\nisGreaterThan = abd", 'value greater numeric strings' => "value = 10\nisGreaterThan = 9.5",
            'isLessThan' => "value = 10\nisLessThan = 11", 'isLessThan equal' => "value = 10\nisLessThan = 10",
            'equals' => "value = 1.0\nequals = 1", 'equals strings' => "value = abc\nequals = ABC", 'equals stdWrap' => "value.field = int\nequals = 7",
            'contains' => "value = Hello World\ncontains = World", 'contains empty' => "value = Hello\ncontains =",
            'startsWith' => "value = Hello\nstartsWith = He", 'endsWith' => "value = Hello\nendsWith = lo", 'endsWith false' => "value = Hello\nendsWith = He",
            'isInList' => "value = 1,2,3\nisInList = 2", 'isInList false' => "value = 1,2,3\nisInList = 4",
            'bitAnd' => "value = 4\nbitAnd = 6", 'bitAnd false' => "value = 1\nbitAnd = 6", 'bitAnd zero' => "value = 0\nbitAnd = 6",
            'negate' => "isTrue = 1\nnegate = 1", 'combined' => "isTrue = 1\nvalue = 5\nisGreaterThan = 6\nequals = 5\nnegate = 0",
            'flag false skips comparisons' => "isTrue = 0\nvalue.cObject = LOAD_REGISTER\nvalue.cObject.X = 1\nequals = 1",
        ];
        foreach ($cases as $name => $typoScript) {
            yield ['name' => 'checkIf ' . $name, 'call' => 'checkIf', 'conf' => self::ts($typoScript)];
        }
    }
}
