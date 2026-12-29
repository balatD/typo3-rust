<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Extbase\Tests\Functional\Mvc\Controller\FileUploadControllerTest;
use TYPO3\CMS\Frontend\Http\Application;
use TYPO3\CMS\RustOracle\Extbase\ExtbaseRecording;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/../../extbase/oracle/oracle_extension.php';
require_once __DIR__ . '/../../extbase/oracle/ExtbaseRecording.php';

/**
 * Records requests of pages with Extbase plugins: which controller and action runs, forwards,
 * redirects, views, links and forms, access checks and rate limits, uncached actions, and the
 * plugins of upstream's fixture extensions with their database afterwards.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/FrontendExtbaseOracleTest.php
 */
final class FrontendExtbaseOracleTest extends FrontendLoginOracleTest
{
    use ExtbaseRecording;

    protected const FIXTURE = 'frontend-extbase.json';

    private const PLUGIN = 'tx_rustoracleextbase_main';
    private const GUARDED = 'tx_rustoracleextbase_guarded';
    private const EDITING = 'tx_blogexample_blogpostediting';
    private const UPLOAD = 'tx_extbaseupload_pi1';
    private const UPLOADS = 'typo3/sysext/extbase/Tests/Functional/Mvc/Controller/Fixture/Uploads/';

    protected array $coreExtensionsToLoad = ['fluid_styled_content'];

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/blog_example',
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/test_validators',
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/action_controller_test',
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/action_controller_argument_test',
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/extbase_upload',
        'crates/extbase/oracle/Extensions/rust_oracle_extbase',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'encryptionKey' => '1234123412341234123412341234123412341234123412341234123412341234',
            'caching' => [
                'cacheConfigurations' => [
                    'pages' => ['backend' => \TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend::class],
                ],
            ],
        ],
    ];

    protected function importFixtures(): void
    {
        parent::importFixtures();
        $this->importCSVDataSet(__DIR__ . '/ExtbaseFixtures/blog.csv');
    }

    /**
     * The tests run on the command line, where flash messages render as plain text.
     */
    protected function handle(Application $application, ServerRequestInterface $request): ResponseInterface
    {
        $initialize = static fn(bool $cli) => Environment::initialize(
            Environment::getContext(),
            $cli,
            Environment::isComposerMode(),
            Environment::getProjectPath(),
            Environment::getPublicPath(),
            Environment::getVarPath(),
            Environment::getConfigPath(),
            Environment::getCurrentScript(),
            Environment::isWindows() ? 'WINDOWS' : 'UNIX',
        );
        $initialize(false);
        try {
            return parent::handle($application, $request);
        } finally {
            $initialize(true);
        }
    }

    protected function observedTables(): array
    {
        $connection = $this->connection();
        $rows = static fn(string $query): array => $connection->executeQuery($query)->fetchAllAssociative();
        return parent::observedTables() + [
            'blogs' => $rows('SELECT * FROM tx_blogexample_domain_model_blog ORDER BY uid'),
            'categories' => $rows('SELECT * FROM sys_category_record_mm ORDER BY uid_foreign, uid_local'),
            'events' => $rows('SELECT * FROM tx_rustoracleextbase_event ORDER BY uid'),
        ] + self::uploads($rows);
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['confVars']['EXTCONF']['extbase'] = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'];
        return $environment + ['persistenceClasses' => self::persistenceClasses($this->get(PackageManager::class))];
    }

    public static function scenarios(): \Generator
    {
        yield from self::mvcScenarios();
        yield from self::configurationScenarios();
        yield from self::viewScenarios();
        yield from self::accessScenarios();
        yield from self::cacheScenarios();
        yield from self::argumentScenarios();
        yield from self::blogScenarios();
        yield from self::uploadScenarios();
    }

    /**
     * A request of the page with parameters of a plugin.
     */
    private static function plugin(array $parameters, array $options = [], string $namespace = self::PLUGIN, int $page = 1): array
    {
        $path = [1 => '/', 2 => '/public', 30 => '/blogs', 33 => '/editing', 34 => '/plugins'][$page];
        if ($parameters === []) {
            return self::get_($path, $options);
        }
        return self::get_($path . '?{cHash:id=' . $page . '&' . http_build_query([$namespace => $parameters], '', '&', PHP_QUERY_RFC3986) . '}', $options);
    }

    private static function submit(array $body, array $parameters = [], string $namespace = self::PLUGIN, int $page = 1, array $options = []): array
    {
        return ['method' => 'POST', 'body' => $body === [] ? [] : [$namespace => $body]] + self::plugin($parameters, $options, $namespace, $page);
    }

    private static function typoScript(string ...$lines): array
    {
        return ['page >', "@import 'EXT:rust_oracle_extbase/Configuration/TypoScript/setup.typoscript'", ...$lines];
    }

    /**
     * Steps with a page that has a single plugin.
     */
    private static function scenario(array $steps, string ...$typoScript): array
    {
        return [$steps, [], self::typoScript(...$typoScript)];
    }

    private static function mvcScenarios(): \Generator
    {
        yield 'default and requested actions' => self::scenario([
            self::plugin([]),
            self::plugin(['action' => 'info']),
            self::plugin(['action' => 'info', 'a' => '1', 'b' => ['c' => 'x', 'd' => ['e']], '__internal' => 'i', '@action' => 'x', '@extension' => 'x']),
            self::plugin(['action' => '', 'controller' => '']),
            self::plugin(['controller' => 'Other']),
            self::plugin(['controller' => 'Other', 'action' => 'info', 'x' => 'y']),
            self::plugin(['controller' => 'Plugin', 'action' => 'info', 'format' => 'x/m.l']),
            self::plugin(['action' => 'info', 'format' => '']),
            self::plugin(['action' => 'info', 'format' => ['html']]),
            self::get_('/?' . http_build_query([self::PLUGIN => 'text'])),
        ]);
        $refused = [
            'an action that is not registered' => ['action' => 'secret'],
            'an action of another controller' => ['action' => 'guarded'],
            'a registered action of another plugin' => ['controller' => 'Other', 'action' => 'second'],
            'an action that is not public' => ['controller' => 'Other', 'action' => 'secret'],
            'an action in another case' => ['action' => 'Info'],
            'an action as array' => ['action' => ['info']],
            'a method of the base class' => ['action' => 'error'],
            'a registered action without method' => ['action' => 'missingMethod'],
            'a controller that is not registered' => ['controller' => 'Guarded', 'action' => 'open'],
            'a controller in another case' => ['controller' => 'other', 'action' => 'info'],
            'a controller by class name' => ['controller' => 'TYPO3\\CMS\\RustOracleExtbase\\Controller\\OtherController', 'action' => 'info'],
            'a controller as array' => ['controller' => ['Other']],
        ];
        foreach ($refused as $name => $parameters) {
            yield 'refused: ' . $name => self::scenario([self::plugin($parameters)]);
            yield 'default action for: ' . $name => self::scenario(
                [self::plugin($parameters)],
                'plugin.tx_rustoracleextbase.mvc.callDefaultActionIfActionCantBeResolved = 1'
            );
            yield 'page not found for: ' . $name => self::scenario(
                [self::plugin($parameters)],
                'plugin.tx_rustoracleextbase.mvc.callDefaultActionIfActionCantBeResolved = 1',
                'plugin.tx_rustoracleextbase.mvc.throwPageNotFoundExceptionIfActionCantBeResolved = 1'
            );
        }
        yield 'argument names' => self::scenario([
            self::plugin(['action' => 'info', 0 => 'zero']),
            self::submit(['' => 'empty'], ['action' => 'info']),
        ]);
        yield 'parameters of the body' => self::scenario([
            self::submit(['action' => 'info', 'a' => 'body', 'c' => ['x' => '1']], ['action' => 'list', 'a' => 'url', 'b' => 'url', 'c' => ['x' => '0', 'y' => '2']]),
            self::submit([], ['action' => 'info', 'a' => 'url']),
            ['body' => 'text'] + self::submit(['x' => 'y'], ['action' => 'info']),
        ]);
        yield 'forwards' => self::scenario([
            self::plugin(['action' => 'forward']),
            self::plugin(['action' => 'forward', 'keep' => '1', 'x' => 'y']),
            self::plugin(['action' => 'forward', 'controllerName' => 'Other']),
            self::plugin(['action' => 'forward', 'controllerName' => 'Other', 'to' => 'secret']),
            self::plugin(['action' => 'forward', 'extensionName' => 'BlogExample']),
            self::plugin(['action' => 'forward', 'to' => 'nowhere']),
            self::plugin(['action' => 'loop']),
        ]);
        yield 'forward to an unknown controller' => self::scenario([self::plugin(['action' => 'forward', 'controllerName' => 'Nobody'])]);
        yield 'redirects' => self::scenario([
            self::plugin(['action' => 'redirect']),
            self::plugin(['action' => 'redirect', 'to' => 'list', 'with' => ['a' => '1', 'b' => ['c' => 'ä']]]),
            self::plugin(['action' => 'redirect', 'to' => 'index', 'controllerName' => 'Other']),
            self::plugin(['action' => 'redirect', 'to' => 'second', 'controllerName' => 'Other']),
            self::plugin(['action' => 'redirect', 'to' => 'list', 'controllerName' => 'Blog', 'extensionName' => 'BlogExample']),
            self::plugin(['action' => 'redirect', 'pageUid' => '2', 'statusCode' => '301']),
            self::plugin(['action' => 'redirect', 'pageUid' => '4711']),
            self::plugin(['action' => 'redirect', 'to' => 'list'], ['server' => ['HTTPS' => 'on']]),
        ]);
        yield 'redirects to addresses' => self::scenario(array_map(
            static fn(string $uri): array => self::plugin(['action' => 'redirectUri', 'uri' => $uri]),
            ['/public', 'public?x=1', 'https://typo3.org/x', '//example.com/y', 'mailto:me@example.com', ''],
        ));
        yield 'status' => self::scenario([
            self::plugin(['action' => 'status']),
            self::plugin(['action' => 'status', 'content' => 'No <b>more</b>']),
        ]);
        yield 'headers and content type' => self::scenario([
            self::plugin(['action' => 'header']),
            self::plugin(['action' => 'header']),
            self::plugin(['action' => 'json']),
            self::plugin(['action' => 'json']),
        ]);
        yield 'exception of an action' => self::scenario([self::plugin(['action' => 'exception'])]);
        yield 'exception with the production handler' => self::scenario(
            [
                self::plugin(['action' => 'exception']),
                self::plugin(['action' => 'secret']),
                self::plugin(['action' => 'status']),
            ],
            'config.contentObjectExceptionHandler = 1',
            'config.contentObjectExceptionHandler.errorMessage = Oops',
        );
        yield 'page not found with the production handler' => self::scenario(
            [self::plugin(['action' => 'secret'])],
            'config.contentObjectExceptionHandler = 1',
            'config.contentObjectExceptionHandler.errorMessage = Oops',
            'plugin.tx_rustoracleextbase.mvc.throwPageNotFoundExceptionIfActionCantBeResolved = 1',
        );
        $sites = [
            'oracle' => [
                ['rootPageId' => 1, 'base' => 'http://website.local/'],
                [
                    ['languageId' => 0, 'title' => 'English', 'navigationTitle' => '', 'base' => '/', 'locale' => 'en_US.UTF8', 'flag' => 'global'],
                    ['languageId' => 1, 'title' => 'Deutsch', 'navigationTitle' => '', 'base' => '/de/', 'locale' => 'de_DE.UTF8', 'flag' => 'global', 'fallbackType' => 'fallback', 'fallbacks' => '0'],
                ],
                [['errorCode' => 404, 'errorHandler' => 'Page', 'errorContentSource' => 't3://page?uid=2']],
            ],
        ];
        $parts = [
            'page.headerData.10 = TEXT',
            'page.headerData.10.data = page:title',
            'page.headerData.10.wrap = <meta name="header-data" content="|">',
            'page.footerData.10 = TEXT',
            'page.footerData.10.data = page:title',
            'page.meta.description.data = page:title',
            'page.meta.og:title = Fixed',
            'page.jsInline.10 = TEXT',
            'page.jsInline.10.data = page:title',
            'page.cssInline.10 = TEXT',
            'page.cssInline.10.data = page:uid',
            'page.cssInline.10.wrap = .page-| {}',
            'config.moveJsFromHeaderToFooter = 1',
            'plugin.tx_rustoracleextbase.mvc.throwPageNotFoundExceptionIfActionCantBeResolved = 1',
            'page.5 = FLUIDTEMPLATE',
            'page.5.template = TEXT',
            'page.5.template.value = <f:asset.css identifier="asset">.asset {}</f:asset.css><f:asset.script identifier="script">let a = 1;</f:asset.script>',
        ];
        $steps = [self::plugin(['action' => 'secret']), self::plugin([]), self::plugin(['action' => 'secret'], ['time' => 5]), self::get_('/public')];
        yield 'error page of a plugin' => [$steps, [], self::typoScript(...$parts), [], $sites];
        yield 'error page of a plugin without cache' => [$steps, [], self::typoScript(...[...$parts, 'config.no_cache = 1']), [], $sites];
        yield 'error page of a plugin in an uncached part' => [
            $steps, [], self::typoScript(...[...$parts, 'page.20 = COA_INT', 'page.20.10 < page.10', 'page.10 >']), [], $sites,
        ];
        // Only a page without access leads to the login
        $sites['oracle'][2] = [['errorCode' => 403, 'errorHandler' => 'LoginRedirect', 'loginRedirectTarget' => 't3://page?uid=2']];
        yield 'refused access with a redirect to the login' => [
            [self::plugin(['action' => 'login'], [], self::GUARDED), self::get_('/members')],
            [], self::typoScript('page.10.pluginName = Guarded'), [], $sites,
        ];
        yield 'json view' => self::scenario(
            [
                self::plugin([], [], 'tx_rustoracleextbase_json'),
                self::plugin(['action' => 'named'], [], 'tx_rustoracleextbase_json'),
            ],
            'page.10.pluginName = Json'
        );
    }

    private static function configurationScenarios(): \Generator
    {
        $info = self::plugin(['action' => 'info']);
        yield 'settings of the content object' => self::scenario(
            [$info],
            'page.10.settings.class = content object',
            'page.10.settings.nested.a = 3',
            'page.10.persistence.storagePid = 31',
            'config.tx_extbase.settings.global = 1',
            'plugin.tx_rustoracleextbase.settings.nested = value',
        );
        $storagePids = [
            'fixed' => ['31,32'],
            'recursive' => ['31', 'plugin.tx_rustoracleextbase.persistence.recursive = 1'],
            'recursive from the root' => ['1,31', 'plugin.tx_rustoracleextbase_main.persistence.recursive = 9'],
            'stdWrap' => ['', 'plugin.tx_rustoracleextbase.persistence.storagePid.field = uid', 'plugin.tx_rustoracleextbase.persistence.storagePid.wrap = 3|'],
            'stdWrap with value' => ['31', 'plugin.tx_rustoracleextbase.persistence.storagePid.wrap = |,32', 'plugin.tx_rustoracleextbase.persistence.recursive = 1'],
        ];
        foreach ($storagePids as $name => $lines) {
            $pid = array_shift($lines);
            yield 'storage page: ' . $name => self::scenario([$info], 'plugin.tx_rustoracleextbase.persistence.storagePid = ' . $pid, ...$lines);
        }
        yield 'plugin namespace' => self::scenario(
            [self::plugin(['action' => 'info', 'a' => '1'], [], 'own'), $info, self::plugin([], [], 'own'), self::plugin(['action' => 'redirect'], [], 'own')],
            'plugin.tx_rustoracleextbase_main.view.pluginNamespace = own',
        );
        yield 'template paths' => self::scenario(
            [self::plugin([]), self::plugin(['action' => 'layout'])],
            'plugin.tx_rustoracleextbase.view.templateRootPaths.10 = EXT:rust_oracle_extbase/Resources/Private/Other/Templates/',
        );
        yield 'template paths with the default first' => self::scenario(
            [self::plugin([])],
            'plugin.tx_rustoracleextbase.view.templateRootPaths.10 = EXT:rust_oracle_extbase/Resources/Private/Other/Templates/',
            'plugin.tx_rustoracleextbase.view.templateRootPaths.20 = EXT:rust_oracle_extbase/Resources/Private/Templates/',
        );
        foreach (['2', 'auto', '4711', '0'] as $pid) {
            yield 'default page ' . $pid => self::scenario(
                [self::plugin([]), self::plugin(['action' => 'uris']), self::plugin(['action' => 'redirect'])],
                'plugin.tx_rustoracleextbase_main.view.defaultPid = ' . $pid,
                'plugin.tx_rustoracleextbase_second.view.defaultPid = ' . $pid,
            );
        }
        yield 'default page of a plugin on two pages' => [
            [self::plugin(['action' => 'redirect'])],
            [],
            self::typoScript('plugin.tx_rustoracleextbase_main.view.defaultPid = auto'),
            ["INSERT INTO tt_content (pid, CType) VALUES (2, 'rustoracleextbase_main')"],
        ];
        yield 'plugin that is not registered' => self::scenario([self::plugin([])], 'page.10.pluginName = Unknown');
        yield 'content elements' => [
            [
                self::plugin([], [], self::PLUGIN, 34),
                self::plugin(['action' => 'info'], [], 'flex', 34),
                self::plugin(['action' => 'secret'], [], 'flex', 34),
                self::plugin(['action' => 'uncached'], [], 'flex', 34),
                self::plugin(['x' => 'y'], [], 'tx_rustoracleextbase_second', 34),
            ],
            [],
            self::contentElements(),
        ];
        yield 'content elements ignoring empty settings' => [
            [self::plugin(['action' => 'info'], [], 'flex', 34)],
            [],
            [...self::contentElements(), 'plugin.tx_rustoracleextbase.ignoreFlexFormSettingsIfEmpty = nested.a, class, missing'],
        ];
    }

    private static function contentElements(): array
    {
        return [
            'page >',
            "@import 'EXT:fluid_styled_content/Configuration/TypoScript/setup.typoscript'",
            "@import 'EXT:rust_oracle_extbase/Configuration/TypoScript/setup.typoscript'",
            'page.10 >',
            'page.10 = CONTENT',
            'page.10.table = tt_content',
            'page.10.select.orderBy = sorting',
        ];
    }

    private static function viewScenarios(): \Generator
    {
        foreach (['', '/de'] as $language) {
            $request = static function (array $parameters) use ($language): array {
                $request = self::plugin($parameters);
                return ['url' => str_replace('website.local/', 'website.local' . $language . '/', $request['url'])] + $request;
            };
            yield 'views' . ($language ? ' in German' : '') => self::scenario(
                [
                    $request([]),
                    $request(['action' => 'info', 'keep' => 'x']),
                    $request(['action' => 'translate']),
                    $request(['action' => 'layout']),
                    $request(['action' => 'uris', 'keep' => 'x', 'drop' => 'y']),
                ],
                'plugin.tx_rustoracleextbase._LOCAL_LANG.default.overridden = From TypoScript',
            );
        }
        yield 'links with a query string' => self::scenario([self::plugin(['keep' => 'x', 'drop' => 'y'])]);
        yield 'assets' => self::scenario([self::plugin(['action' => 'assets'])], 'config.disableAllHeaderCode = 0');
        yield 'missing template' => self::scenario([self::plugin(['action' => 'withoutTemplate'])]);
        yield 'missing format' => self::scenario([self::plugin(['format' => 'xml'])]);
        yield 'fields' => self::scenario([self::plugin(['action' => 'fields'])]);
        yield 'fields in XHTML' => self::scenario([self::plugin(['action' => 'fields'])], 'config.doctype = xhtml_strict');
        yield 'forms' => self::scenario([self::plugin(['action' => 'form', 'a' => ['ä', 'x' => '1']])]);
        yield 'forms in XHTML' => self::scenario([self::plugin(['action' => 'form'])], 'config.doctype = xhtml_strict');
        yield 'paginated lists' => self::scenario(array_map(
            static fn(array $parameters): array => self::plugin(['action' => 'pages'] + $parameters),
            [[], ['page' => '3'], ['page' => '5', 'links' => '4'], ['page' => '99'], ['size' => '50'], ['page' => '3', 'links' => '0'], ['page' => '4', 'size' => '2', 'links' => '5']],
        ));
        yield 'paginated lists with invalid pages' => self::scenario([
            self::plugin(['action' => 'pages', 'page' => '0']),
            self::plugin(['action' => 'pages', 'size' => '0']),
            ...array_map(
                static fn(array $parameters): array => self::plugin(['action' => 'blogs'] + $parameters),
                [[], ['page' => '2'], ['page' => '9'], ['size' => '1', 'page' => '2'], ['size' => '10'], ['page' => '0'], ['size' => '0']]
            ),
        ]);
        yield 'flash messages' => self::scenario([
            self::plugin(['action' => 'flash']),
            self::plugin(['action' => 'messages', 'add' => 'Now <b>']),
            self::plugin(['action' => 'messages']),
            self::plugin(['action' => 'flash', 'to' => 'messages']),
            self::plugin(['action' => 'flash']),
            self::plugin(['action' => 'messages'], ['browser' => 'other']),
            self::plugin(['action' => 'messages']),
        ]);
        yield 'flash messages of a user' => self::scenario([
            self::login(),
            self::plugin(['action' => 'flash']),
            self::plugin(['action' => 'messages']),
        ]);
        yield 'links and forms outside of Extbase' => [
            [self::get_('/')],
            [],
            [
                'page >',
                'page = PAGE',
                'page.10 = FLUIDTEMPLATE',
                'page.10.template = TEXT',
                "page.10.template.value = <f:link.action extensionName=\"Rust_Oracle\" pluginName=\"Main\" controller=\"Plugin\" action=\"info\" arguments=\"{a: 1}\" pageUid=\"2\" section=\"s\" target=\"_blank\">link</f:link.action> {f:uri.action(extensionName: 'X', pluginName: 'Y', controller: 'Z', action: 'a')} <f:form.submit value=\"x\" />",
            ],
        ];
        foreach ([
            'link' => '<f:link.action action="info">link</f:link.action>',
            'form' => '<f:form action="info">form</f:form>',
            'field' => '<f:form.textfield name="x" />',
            'validation results' => '<f:form.validationResults>x</f:form.validationResults>',
            'flash messages' => '<f:flashMessages />',
        ] as $name => $template) {
            yield 'refused outside of Extbase: ' . $name => [
                [self::get_('/')],
                [],
                ['page >', 'page = PAGE', 'page.10 = FLUIDTEMPLATE', 'page.10.template = TEXT', 'page.10.template.value = ' . $template],
            ];
        }
    }

    private static function accessScenarios(): \Generator
    {
        $guarded = static fn(string $action, array $parameters = [], array $options = []): array
            => self::plugin(['action' => $action] + $parameters, $options, self::GUARDED);
        $plugin = 'page.10.pluginName = Guarded';
        foreach (['login', 'group', 'groupName', 'groups', 'callback', 'service', 'several'] as $action) {
            foreach (['anonymous' => null, 'member' => 'member', 'premium' => 'premium', 'nogroup' => 'nogroup'] as $name => $user) {
                yield 'access of ' . $name . ' to ' . $action => self::scenario([
                    ...($user !== null ? [self::get_('/'), self::login($user)] : []),
                    $guarded($action),
                    $guarded($action, ['pass' => 'yes']),
                ], $plugin, 'page.40 = USER_INT', 'page.40.userFunc = TYPO3\\CMS\\RustOracleLogin\\UserFunctions->requestToken');
            }
        }
        yield 'refused access with the production handler' => self::scenario(
            [$guarded('login')],
            $plugin,
            'config.contentObjectExceptionHandler = 1',
        );
        yield 'refused access inside a page view' => [
            [$guarded('login'), $guarded('open')],
            [],
            self::typoScript(
                $plugin,
                'lib.plugin < page.10',
                'page.10 >',
                'page.10 = FLUIDTEMPLATE',
                'page.10.template = TEXT',
                'page.10.template.value = <main><f:cObject typoscriptObjectPath="lib.plugin" /></main>',
            ),
        ];
        $other = ['server' => ['REMOTE_ADDR' => '10.0.0.1'], 'browser' => 'other'];
        yield 'rate limit' => self::scenario([
            $guarded('limited'),
            $guarded('limited', ['x' => '1']),
            $guarded('limited', ['x' => '2']),
            $guarded('limited', ['x' => '3'], $other),
            $guarded('open'),
        ], $plugin);
        yield 'rate limits of two actions' => self::scenario([
            $guarded('limited'),
            $guarded('limited', ['x' => '1']),
            $guarded('limited', ['x' => '2']),
            $guarded('limitedWithMessage', ['pass' => 'yes']),
        ], $plugin);
        yield 'rate limit with a message' => self::scenario([
            $guarded('limitedWithMessage'),
            $guarded('limitedWithMessage', ['pass' => 'yes']),
            $guarded('limitedWithMessage', ['pass' => 'yes']),
            ['url' => str_replace('website.local/', 'website.local/de/', $guarded('limitedWithMessage', ['pass' => 'yes'])['url'])]
                + $guarded('limitedWithMessage'),
            $guarded('limitedWithMessage', ['pass' => 'yes', 'x' => '1'], $other),
        ], $plugin);
    }

    private static function cacheScenarios(): \Generator
    {
        $uncached = self::plugin(['action' => 'uncached']);
        yield 'cached and uncached actions' => self::scenario([
            $uncached,
            ['time' => 10] + $uncached,
            ['time' => 20] + $uncached,
            self::plugin(['action' => 'info']),
            ['time' => 10] + self::plugin(['action' => 'info']),
        ]);
        yield 'uncached action with stdWrap' => self::scenario(
            [$uncached, ['time' => 10] + $uncached, self::plugin(['action' => 'info'])],
            'page.10.stdWrap.wrap = <aside>|</aside>',
        );
        yield 'responses that are not cached' => self::scenario([
            self::plugin(['action' => 'failed']),
            ['time' => 10] + self::plugin(['action' => 'failed']),
            self::plugin(['action' => 'failed', 'statusCode' => '400']),
            ['time' => 10] + self::plugin(['action' => 'failed', 'statusCode' => '400']),
            self::plugin(['action' => 'failed', 'statusCode' => '202']),
            ['time' => 10] + self::plugin(['action' => 'failed', 'statusCode' => '202']),
        ]);
        yield 'responses that clear the page cache' => self::scenario([
            self::plugin([]),
            self::plugin(['action' => 'info']),
            self::plugin(['action' => 'failed', 'statusCode' => '400']),
            self::plugin(['action' => 'info']),
        ], 'config.tx_extbase.persistence.enableAutomaticCacheClearing = 1');
        foreach (['USER', 'USER_INT', 'COA_INT'] as $object) {
            $lines = $object === 'COA_INT'
                ? ['lib.plugin < page.10', 'page.10 >', 'page.10 = COA_INT', 'page.10.10 < lib.plugin']
                : ['page.10 = ' . $object, 'page.10.userFunc = TYPO3\\CMS\\Extbase\\Core\\Bootstrap->run'];
            yield 'plugin as ' . $object => self::scenario([
                $uncached,
                ['time' => 10] + $uncached,
                self::plugin(['action' => 'info']),
                self::plugin(['action' => 'redirect']),
                self::plugin(['action' => 'header']),
                self::plugin(['action' => 'header']),
            ], ...$lines);
        }
        yield 'two plugins on a page' => self::scenario(
            [
                $uncached,
                ['time' => 10] + $uncached,
                self::plugin(['action' => 'info', 'x' => 'y'], [], 'tx_rustoracleextbase_second'),
            ],
            'page.20 < page.10',
            'page.20.pluginName = Second',
        );
    }

    private static function argumentScenarios(): \Generator
    {
        foreach ([
            'all' => ['title' => 'T', 'number' => '7', 'flag' => '1', 'list' => ['a', 'b']],
            'defaults' => ['title' => 'T'],
            'missing' => ['number' => '7'],
            'invalid number' => ['title' => 'T', 'number' => 'x'],
            'array as string' => ['title' => ['T']],
        ] as $name => $parameters) {
            yield 'typed arguments: ' . $name => self::scenario([self::plugin(['action' => 'typed'] + $parameters)]);
        }
        yield 'page not found for a missing argument' => self::scenario(
            [self::plugin(['action' => 'typed'])],
            'plugin.tx_rustoracleextbase.mvc.showPageNotFoundIfRequiredArgumentIsMissingException = 1',
        );

        $namespace = 'tx_actioncontrollertest_pi1';
        $test = static fn(array $parameters, string $controller = 'Test'): array
            => self::plugin(['controller' => $controller] + $parameters, [], $namespace);
        $plugin = ['page.10.extensionName = ActionControllerTest', 'page.10.pluginName = Pi1'];
        yield 'upstream test controller' => self::scenario([
            $test(['action' => 'qux']),
            $test(['action' => 'foo', 'fooParam' => ['value' => 'x']]),
            $test(['action' => 'bar', 'barParam' => 'x']),
            $test(['action' => 'baz', 'bazParam' => ['x']]),
            $test(['action' => 'baz', 'bazParam' => '']),
            $test(['action' => 'validateModel', 'model' => ['value' => 'x']]),
            $test(['action' => 'validateModel', 'model' => ['value' => '']]),
        ], ...$plugin);
        yield 'upstream rate limit' => self::scenario(array_map(
            static fn(int $request): array => $test(['action' => 'testRateLimit', 'model' => ['value' => 'x' . $request]]),
            range(1, 4),
        ), ...$plugin);
        foreach (['feUserRequired', 'feGroupUidRequired', 'feGroupNameRequired', 'oneOfMultipleFeGroupsRequired', 'authorizationWithSimpleCallback', 'authorizationWithCustomServiceClassCallback'] as $action) {
            yield 'upstream access check: ' . $action => self::scenario([
                $test(['action' => 'qux']),
                $test(['action' => $action, 'accessCheckArgument' => '0'], 'AccessCheck'),
                $test(['action' => $action, 'accessCheckArgument' => '1'], 'AccessCheck'),
                self::login(),
                $test(['action' => $action, 'accessCheckArgument' => '1'], 'AccessCheck'),
            ], ...[...$plugin, 'page.40 = USER_INT', 'page.40.userFunc = TYPO3\\CMS\\RustOracleLogin\\UserFunctions->requestToken']);
        }

        $namespace = 'tx_actioncontrollerargumenttest_pi1';
        foreach (['model' => 'Model', 'dto' => 'Dto'] as $name => $type) {
            yield 'validation error returns to the form: ' . $name => self::scenario([
                self::plugin(['action' => $name], [], $namespace),
                self::submit(
                    self::hiddenFields($namespace, $name) + [$name => ['value' => 'changed']],
                    ['controller' => 'ArgumentTest', 'action' => 'validate' . $type],
                    $namespace
                ),
                self::submit(
                    [$name => ['value' => 'changed']],
                    ['controller' => 'ArgumentTest', 'action' => 'validate' . $type],
                    $namespace
                ),
            ], 'page.10.extensionName = ActionControllerArgumentTest', 'page.10.pluginName = Pi1');
        }
    }

    /**
     * What a form of the previous response submits besides its visible fields.
     */
    private static function hiddenFields(string $namespace, string $object = ''): array
    {
        $field = static fn(string $name): string => '{field:' . $namespace . $name . '}';
        return [
            '__referrer' => [
                '@extension' => $field('[__referrer][@extension]'),
                '@controller' => $field('[__referrer][@controller]'),
                '@action' => $field('[__referrer][@action]'),
                'arguments' => $field('[__referrer][arguments]'),
                '@request' => $field('[__referrer][@request]'),
            ],
            '__trustedProperties' => $field('[__trustedProperties]'),
        ];
    }

    private static function uploadTypoScript(): array
    {
        return self::typoScript(
            "@import 'EXT:extbase_upload/Configuration/TypoScript/setup.typoscript'",
            'page.10.extensionName = ExtbaseUpload',
            'page.10.pluginName = Pi1',
            'plugin.tx_extbaseupload.persistence.storagePid = 1',
            'plugin.tx_extbaseupload.view.partialRootPaths.10 = EXT:rust_oracle_extbase/Resources/Private/Upload/Partials/',
        );
    }

    /**
     * @param string|string[] $files names in upstream's directory of uploads
     */
    private static function upload(string $property, string|array $files, array $item = [], string $action = 'create', array $body = []): array
    {
        $uploaded = [];
        foreach ((array)$files as $index => $file) {
            $field = self::UPLOAD . '[item][' . $property . ']' . (is_array($files) ? '[' . $index . ']' : '');
            $uploaded[$field] = ['source' => self::UPLOADS . $file, 'name' => $file];
        }
        return ['uploadedFiles' => $uploaded] + self::submit(
            $body + self::hiddenFields(self::UPLOAD) + ['item' => $item + ['title' => 'Uploaded']],
            ['action' => $action],
            self::UPLOAD
        );
    }

    private static function uploadScenarios(): \Generator
    {
        $scenario = static fn(array $steps, string ...$lines): array => [$steps, [], [...self::uploadTypoScript(), ...$lines]];
        $new = self::plugin(['action' => 'new'], [], self::UPLOAD);
        $list = self::plugin([], [], self::UPLOAD);
        $edit = self::plugin(['action' => 'edit', 'item' => '1'], [], self::UPLOAD);
        foreach (FileUploadControllerTest::fileUploadDataProvider() as $name => $case) {
            yield 'upload ' . $name => $scenario([$new, self::upload($case['property'], $case['filename'])]);
        }
        yield 'upload of several files' => $scenario([
            $new,
            self::upload('fileImageMulti', ['test.jpg', 'test.jpg']),
            $edit,
            self::upload('fileImageMulti', ['test.jpg', 'test.pdf'], ['__identity' => '1'], 'update'),
            $list,
        ]);
        yield 'replaced upload' => $scenario([
            $new,
            self::upload('fileUnrestrictedSingle', 'test.jpg'),
            $edit,
            self::upload('fileUnrestrictedSingle', 'test.txt', ['__identity' => '1'], 'update'),
            $edit,
        ]);
        $delete = static fn(string $id): array => ['@delete' => ['item' => ['x' => '{checkbox:' . $id . '}']]];
        yield 'deleted upload' => $scenario([
            $new,
            self::upload('fileUnrestrictedSingle', 'test.jpg'),
            $edit,
            self::upload('', [], ['__identity' => '1'], 'update', $delete('delete-fileUnrestrictedSingle')),
            $edit,
        ]);
        yield 'deleted upload with a forged signature' => $scenario([
            $new,
            self::upload('fileUnrestrictedSingle', 'test.jpg'),
            $edit,
            self::upload('', [], ['__identity' => '1'], 'update', ['@delete' => ['item' => ['x' => '{"property":"fileUnrestrictedSingle","fileReference":1}' . str_repeat('a', 40)]]]),
            $edit,
        ]);
        yield 'deleted upload of another record' => $scenario([
            $new,
            self::upload('fileUnrestrictedSingle', 'test.jpg'),
            $new,
            self::upload('fileUnrestrictedSingle', 'test.txt'),
            $edit,
            self::upload('', [], ['__identity' => '2'], 'update', $delete('delete-fileUnrestrictedSingle')),
            $list,
        ]);
        yield 'upload that needs a login' => $scenario([$new, self::upload('fileImageSingle', 'test.jpg', [], 'createWithLoginRequired')]);
        yield 'upload with a rate limit' => $scenario([
            $new,
            self::upload('fileImageSingle', 'test.jpg', [], 'createWithRateLimit'),
            $new,
            self::upload('fileImageSingle', 'test.jpg', [], 'createWithRateLimit'),
        ]);
        yield 'upload without form' => $scenario([
            self::upload('fileImageSingle', 'test.jpg', [], 'create', ['__trustedProperties' => '']),
        ]);
        yield 'upload to the plugin itself' => $scenario([
            ['uploadedFiles' => [self::UPLOAD => ['source' => self::UPLOADS . 'test.jpg', 'name' => 'test.jpg']]]
                + self::submit(['x' => 'y'], ['action' => 'list'], self::UPLOAD),
        ]);
        yield 'upload to another plugin' => $scenario([
            ['uploadedFiles' => ['tx_other[file]' => ['source' => self::UPLOADS . 'test.jpg', 'name' => 'test.jpg'], 'file' => ['source' => self::UPLOADS . 'test.jpg', 'name' => 'test.jpg']]]
                + self::submit(['x' => 'y'], ['action' => 'list'], self::UPLOAD),
        ]);
    }

    private static function blogScenarios(): \Generator
    {
        $typoScript = [
            'page >',
            "@import 'EXT:blog_example/Configuration/TypoScript/setup.typoscript'",
            ...array_slice(self::contentElements(), 1),
            'plugin.tx_blogexample.persistence.storagePid = 31',
            'plugin.tx_blogexample.settings.pidNewRecords = 31',
        ];
        $scenario = static fn(array $steps, string ...$lines): array => [$steps, [], [...$typoScript, ...$lines]];
        $blogs = static fn(array $parameters): array => self::plugin($parameters, [], 'tx_blogexample_blogs', 30);
        yield 'cached blog list' => $scenario([
            $blogs([]),
            $blogs([]),
            $blogs(['action' => 'details', 'blog' => '1']),
            $blogs(['action' => 'details', 'blog' => '1']),
            $blogs(['action' => 'details', 'blog' => '99']),
            $blogs(['action' => 'testForm']),
        ]);
        yield 'cached blog list with subpages' => $scenario([$blogs([])], 'plugin.tx_blogexample.persistence.recursive = 1');
        yield 'blog that does not exist' => $scenario([$blogs(['action' => 'testSingle', 'blog' => '99'])]);
        yield 'page not found for a blog that does not exist' => $scenario(
            [$blogs(['action' => 'testSingle', 'blog' => '99'])],
            'plugin.tx_blogexample.mvc.showPageNotFoundIfTargetNotFoundException = 1',
        );
        yield 'forward with an object' => $scenario([$blogs(['action' => 'testForward', 'blogPost' => '1'])]);
        $list = self::plugin([], [], self::EDITING, 33);
        $edit = self::plugin(['action' => 'edit', 'controller' => 'BlogPostEditing', 'blog' => '1'], [], self::EDITING, 33);
        $hidden = self::hiddenFields(self::EDITING);
        $save = static fn(array $body): array => self::submit($body, ['action' => 'persist', 'controller' => 'BlogPostEditing'], self::EDITING, 33);
        $create = static fn(array $body): array => self::submit($body, ['action' => 'create', 'controller' => 'BlogPostEditing'], self::EDITING, 33);
        yield 'list and view of the editing plugin' => $scenario([
            $list,
            self::plugin(['action' => 'view', 'controller' => 'BlogPostEditing', 'blog' => '2'], [], self::EDITING, 33),
        ]);
        yield 'editing a blog' => $scenario([
            $blogs([]),
            // Only cleared by the clearCacheCmd of the storage page
            $blogs(['action' => 'testForm']),
            $edit,
            $save($hidden + ['blog' => ['__identity' => '1', 'title' => 'Changed', 'categories' => ['2', '3']], 'submit' => 'save']),
            $list,
            $blogs([]),
        ]);
        yield 'editing a blog with an invalid title' => $scenario([
            $edit,
            $save($hidden + ['blog' => ['__identity' => '1', 'title' => str_repeat('long ', 30), 'categories' => ['2']], 'submit' => 'save']),
            $list,
        ]);
        yield 'creating a blog' => $scenario([
            self::plugin(['action' => 'new', 'controller' => 'BlogPostEditing'], [], self::EDITING, 33),
            $create($hidden + ['blog' => ['title' => 'New blog', 'categories' => ['1']], 'submit' => 'create']),
            $list,
        ]);
        yield 'creating a blog with an invalid title' => $scenario([
            self::plugin(['action' => 'new', 'controller' => 'BlogPostEditing'], [], self::EDITING, 33),
            $create($hidden + ['blog' => ['title' => str_repeat('long ', 30), 'categories' => ''], 'submit' => 'create']),
        ]);
        $forged = [
            'without trusted properties' => ['__trustedProperties' => ''] + $hidden,
            'with changed trusted properties' => ['__trustedProperties' => 'x' . $hidden['__trustedProperties']] + $hidden,
            'with short trusted properties' => ['__trustedProperties' => 'x'] + $hidden,
        ];
        foreach ($forged as $name => $fields) {
            yield 'editing a blog ' . $name => $scenario([
                $edit,
                $save($fields + ['blog' => ['__identity' => '1', 'title' => 'Changed']]),
                $list,
            ]);
        }
        $new = self::plugin(['action' => 'new', 'controller' => 'BlogPostEditing'], [], self::EDITING, 33);
        yield 'editing a blog with the form for new blogs' => $scenario([
            $new,
            $save($hidden + ['blog' => ['__identity' => '1', 'title' => 'Changed']]),
            $list,
        ]);
        yield 'creating a blog with the form of another blog' => $scenario([
            $edit,
            $create($hidden + ['blog' => ['title' => 'Forged']]),
            $list,
        ]);
        yield 'editing and creating blogs without any token' => $scenario([
            $save(['blog' => ['__identity' => '1', 'title' => 'Changed']]),
            $create(['blog' => ['title' => 'Forged']]),
            $create(['blog' => []]),
            $list,
        ]);
        yield 'editing another blog with the form of a blog' => $scenario([
            $edit,
            $save($hidden + ['blog' => ['__identity' => '2', 'title' => 'Changed']]),
            $list,
        ]);
        yield 'editing a blog of another storage page' => $scenario([
            $edit,
            $save($hidden + ['blog' => ['__identity' => '3', 'title' => 'Changed']]),
            $list,
        ]);
        foreach (['record', 'modify'] as $mode) {
            $configuration = ['EXTCONF' => ['rust_oracle_events' => $mode]];
            yield 'events (' . $mode . ') of a list' => [[$blogs([])], $configuration, $typoScript];
            yield 'events (' . $mode . ') of editing' => [
                [
                    $edit,
                    $save($hidden + ['blog' => ['__identity' => '1', 'title' => 'Changed', 'categories' => ['2', '3']]]),
                    $new,
                    $create($hidden + ['blog' => ['title' => 'New blog', 'categories' => ['1']]]),
                    $save(['blog' => ['__identity' => '1']]),
                ],
                $configuration,
                $typoScript,
            ];
            $guarded = static fn(string $action, array $parameters = []): array => self::plugin(['action' => $action] + $parameters, [], self::GUARDED);
            yield 'events (' . $mode . ') of refused actions' => [
                [
                    $guarded('login'),
                    $guarded('callback'),
                    $guarded('groups'),
                    $guarded('limitedWithMessage', ['pass' => 'yes']),
                    $guarded('limitedWithMessage', ['pass' => 'yes', 'x' => '1']),
                ],
                $configuration,
                self::typoScript('page.10.pluginName = Guarded'),
            ];
            yield 'events (' . $mode . ') of a content element' => [[self::get_('/plugins')], $configuration, self::contentElements()];
            yield 'events (' . $mode . ') of an upload' => [
                [
                    self::plugin(['action' => 'new'], [], self::UPLOAD),
                    self::upload('fileImageSingle', 'test.jpg'),
                ],
                $configuration,
                self::uploadTypoScript(),
            ];
        }
        yield 'editing a property that is not in the form' => $scenario([
            $edit,
            $save($hidden + ['blog' => ['__identity' => '1', 'title' => 'Changed', 'description' => 'Forged']]),
            $list,
        ]);
        $invalid = ['blog' => ['__identity' => '1', 'title' => str_repeat('long ', 30)]];
        $referrers = [
            'another action' => ['@request' => '{"@extension":"BlogExample","@controller":"BlogPostEditing","@action":"create"}' . str_repeat('a', 64)],
            'a changed signature' => ['@request' => $hidden['__referrer']['@request'] . 'x'],
            'a short request' => ['@request' => 'x'],
            'changed arguments' => ['arguments' => 'x' . $hidden['__referrer']['arguments']],
            'arguments with the signature of the request' => ['arguments' => $hidden['__referrer']['@request']],
            'the request with the signature of the arguments' => ['@request' => $hidden['__referrer']['arguments']],
            'no arguments' => ['arguments' => ['x']],
            'no request' => ['@request' => ''],
        ];
        foreach ($referrers as $name => $referrer) {
            yield 'invalid form with a referrer with ' . $name => $scenario([
                $edit,
                $save(['__referrer' => $referrer + $hidden['__referrer']] + $hidden + $invalid),
            ]);
        }
    }
}
