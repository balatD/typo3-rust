<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\PageRenderer;

use PHPUnit\Framework\Attributes\Test;
use Psr\EventDispatcher\EventDispatcherInterface;
use Psr\Http\Message\ResponseFactoryInterface;
use Psr\Http\Message\ServerRequestInterface;
use Psr\Http\Message\StreamFactoryInterface;
use TYPO3\CMS\Core\Cache\Backend\NullBackend;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Http\NormalizedParams;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Localization\Locale;
use TYPO3\CMS\Core\MetaTag\EdgeMetaTagManager;
use TYPO3\CMS\Core\MetaTag\GenericMetaTagManager;
use TYPO3\CMS\Core\MetaTag\Html5MetaTagManager;
use TYPO3\CMS\Core\MetaTag\MetaTagManagerRegistry;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\AssetCollector;
use TYPO3\CMS\Core\Page\AssetRenderer;
use TYPO3\CMS\Core\Page\ImportMapFactory;
use TYPO3\CMS\Core\Page\JavaScriptModuleInstruction;
use TYPO3\CMS\Core\Page\PageRenderer;
use TYPO3\CMS\Core\Page\ResourceHashCollection;
use TYPO3\CMS\Core\PageTitle\PageTitleProviderManager;
use TYPO3\CMS\Core\PageTitle\RecordTitleProvider;
use TYPO3\CMS\Core\Resource\RelativeCssPathFixer;
use TYPO3\CMS\Core\Resource\StorageRepository;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\ConsumableNonce;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Directive;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\DirectiveHashCollection;
use TYPO3\CMS\Core\Service\DependencyOrderingService;
use TYPO3\CMS\Core\Service\MarkerBasedTemplateService;
use TYPO3\CMS\Core\SystemResource\Publishing\SystemResourcePublisherInterface;
use TYPO3\CMS\Core\SystemResource\Publishing\UriGenerationOptions;
use TYPO3\CMS\Core\SystemResource\SystemResourceFactory;
use TYPO3\CMS\Core\Tests\Unit\MetaTag\GenericMetaTagManagerTest as UpstreamGenericMetaTagManagerTest;
use TYPO3\CMS\Core\Tests\Unit\Page\AssetCollectorTest as UpstreamAssetCollectorTest;
use TYPO3\CMS\Core\Tests\Functional\Page\AssetRendererTest as UpstreamAssetRendererTest;
use TYPO3\CMS\Core\Tests\Functional\Page\PageRendererTest as UpstreamPageRendererTest;
use TYPO3\CMS\Core\Type\DocType;
use TYPO3\CMS\Core\TypoScript\AST\Node\RootNode;
use TYPO3\CMS\Core\TypoScript\FrontendTypoScript;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Frontend\Page\PageInformation;
use TYPO3\CMS\Seo\MetaTag\OpenGraphMetaTagManager;
use TYPO3\CMS\Seo\MetaTag\TwitterCardMetaTagManager;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records PageRenderer, AssetCollector/AssetRenderer, meta tag, page title and system resource
 * results for the Rust port.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/page-renderer/oracle/PageRendererOracleTest.php
 */
final class PageRendererOracleTest extends FunctionalTestCase
{
    /** All fixture files get this modification time, cache busting URLs carry it. */
    private const MTIME = 1700000000;
    private const NONCE = 'oracle-nonce-0123456789abcdefghijklmnopqrstuvwxyz';
    private const HASH = 'abc123';
    private const EXT = 'EXT:rust_oracle_page_renderer/Resources/Public/';
    private const LABELS = 'EXT:rust_oracle_page_renderer/Resources/Private/Language/locallang.xlf';
    private const UPSTREAM_LABELS = 'EXT:core/Tests/Functional/Page/Fixtures/locallang_pagerenderer.xlf';
    private const VALID_SHA384 = 'sha384-oqVuAfXRKap7fdgcCY5uykM6+R9GqQ8K/uxy9rx7HNQlGYl1kPzQho1wx4JwY8wC';

    protected array $coreExtensionsToLoad = ['seo'];
    protected array $testExtensionsToLoad = [
        'crates/page-renderer/oracle/Extensions/rust_oracle_page_renderer',
        'crates/page-renderer/oracle/Extensions/rust_oracle_page_renderer_two',
        'typo3/sysext/core/Tests/Functional/Fixtures/Extensions/test_system_resources',
    ];
    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['assets' => ['backend' => NullBackend::class]]]],
    ];

    private array $labelRequests = [];

    #[Test]
    public function record(): void
    {
        $this->provideFiles();
        $cases = [];
        foreach ($this->caseDefinitions() as $case) {
            $cases[] = $this->runCase($case);
        }
        $result = [
            'environment' => $this->environment(),
            'cases' => $cases,
        ];
        $flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION;
        $entries = array_map(static fn(array $case): string => json_encode($case, $flags), $cases);
        $json = "{\n" . json_encode('environment', $flags) . ': ' . json_encode($result['environment'], $flags) . ",\n"
            . json_encode('cases', $flags) . ": [\n" . implode(",\n", $entries) . "\n]\n}\n";
        $json = str_replace(
            [Environment::getProjectPath(), rtrim(ORIGINAL_ROOT, '/')],
            ['/instance', '/repository'],
            $json
        );
        file_put_contents(__DIR__ . '/../tests/fixtures/page-renderer.json', $json);
        self::assertNotEmpty($cases);
    }

    private function provideFiles(): void
    {
        $source = __DIR__ . '/Fixtures/public/';
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($source, \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            $target = Environment::getPublicPath() . '/' . substr($file->getPathname(), strlen($source));
            GeneralUtility::mkdir_deep(dirname($target));
            copy($file->getPathname(), $target);
            touch($target, self::MTIME);
        }
        foreach (['rust_oracle_page_renderer', 'rust_oracle_page_renderer_two'] as $extension) {
            $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator(__DIR__ . '/Extensions/' . $extension, \FilesystemIterator::SKIP_DOTS));
            foreach ($iterator as $file) {
                touch($file->getPathname(), self::MTIME);
            }
        }
        clearstatcache();
    }

    private function environment(): array
    {
        $packageManager = $this->get(PackageManager::class);
        $packages = [];
        foreach ([...array_values($packageManager->getActivePackages()), $packageManager->getPackage('typo3/app')] as $package) {
            $resources = $package->getResources();
            $definitions = [];
            foreach ((fn() => $this->resourceDefinitions)->call($resources) as $definition) {
                $prefix = method_exists($definition, 'getPublicPrefix') ? $definition->getPublicPrefix() : null;
                $definitions[] = [
                    'type' => (new \ReflectionClass($definition))->getShortName(),
                    'relativePath' => $definition->getRelativePath(),
                    'publicPrefix' => is_object($prefix) ? ['dynamic' => (new \ReflectionClass($prefix))->getShortName()] : $prefix,
                    'identifier' => $definition->getIdentifier(),
                ];
            }
            $modules = null;
            $configurationFile = $package->getPackagePath() . 'Configuration/JavaScriptModules.php';
            if (is_readable($configurationFile)) {
                $modules = self::encode(require $configurationFile);
            }
            try {
                $version = $package->getPackageMetadata()->getVersion();
            } catch (\Error) {
                $version = null;
            }
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
                'version' => $version,
                'createResourcesOnTheFly' => (fn() => $this->createResourcesOnTheFly)->call($resources),
                'resources' => $definitions,
                'javaScriptModules' => $modules,
            ];
        }
        $storages = [];
        foreach ($this->get(StorageRepository::class)->findAll() as $storage) {
            $configuration = $storage->getConfiguration();
            $storages[] = [
                'uid' => $storage->getUid(),
                'basePath' => $configuration['basePath'] ?? '',
                'pathType' => $configuration['pathType'] ?? '',
                'public' => $storage->isPublic(),
            ];
        }
        $importMap = $this->get(ImportMapFactory::class)->create();
        $labels = [];
        foreach ($this->labelRequests as [$fileRef, $locale]) {
            $labels[] = [
                'fileRef' => $fileRef,
                'locale' => $locale,
                'labels' => self::encode($this->get(LanguageServiceFactory::class)->create(new Locale($locale))->getLabelsFromResource($fileRef)),
            ];
        }
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'projectPathHex' => bin2hex(Environment::getProjectPath()),
            'encryptionKeyHex' => bin2hex($GLOBALS['TYPO3_CONF_VARS']['SYS']['encryptionKey']),
            'context' => (string)Environment::getContext(),
            'fileadminDir' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileadminDir'],
            'mtime' => self::MTIME,
            'packages' => $packages,
            'storages' => $storages,
            'importMaps' => self::encode((fn() => $this->getImportMaps())->call($importMap)),
            'labels' => $labels,
        ];
    }

    private static function encode(mixed $value): mixed
    {
        if (is_float($value)) {
            return ['float' => $value];
        }
        if (is_array($value)) {
            $pairs = [];
            foreach ($value as $key => $item) {
                $pairs[] = [(string)$key, self::encode($item)];
            }
            return ['array' => $pairs];
        }
        if (is_object($value)) {
            return ['object' => get_class($value)];
        }
        return $value;
    }

    private static function exception(\Throwable $e): array
    {
        return ['class' => (new \ReflectionClass($e))->getShortName(), 'code' => $e->getCode()];
    }

    private static function nonceCounts(?ConsumableNonce $nonce): ?array
    {
        if ($nonce === null) {
            return null;
        }
        return [
            'inlineScript' => $nonce->countInline(Directive::ScriptSrcElem),
            'inlineStyle' => $nonce->countInline(Directive::StyleSrcElem),
            'staticScript' => $nonce->countStatic(Directive::ScriptSrcElem),
            'staticStyle' => $nonce->countStatic(Directive::StyleSrcElem),
            'total' => count($nonce),
        ];
    }

    private function createRequest(?array $definition): ?ServerRequestInterface
    {
        if ($definition === null) {
            return null;
        }
        $normalizedParams = $this->createStub(NormalizedParams::class);
        $normalizedParams->method('getSitePath')->willReturn($definition['sitePath']);
        $normalizedParams->method('getSiteUrl')->willReturn($definition['siteUrl']);
        $request = (new ServerRequest($definition['siteUrl']))
            ->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_FE)
            ->withAttribute('normalizedParams', $normalizedParams);
        if ($definition['typoscript'] !== null) {
            $typoScript = new FrontendTypoScript(new RootNode(), [], [], []);
            $typoScript->setConfigArray($definition['typoscript']);
            $request = $request->withAttribute('frontend.typoscript', $typoScript);
        }
        return $request;
    }

    /**
     * Switches between the classic layout of the test instance (public path = project path) and a
     * Composer-like layout with a separate public folder, where extensions are published to _assets.
     */
    private function setLayout(string $layout): void
    {
        $projectPath = Environment::getProjectPath();
        Environment::initialize(
            Environment::getContext(),
            Environment::isCli(),
            $layout === 'composer',
            $projectPath,
            $layout === 'composer' ? $projectPath . '/public' : $projectPath,
            Environment::getVarPath(),
            Environment::getConfigPath(),
            Environment::getCurrentScript(),
            Environment::isWindows() ? 'WINDOWS' : 'UNIX'
        );
    }

    private function setVersionNumberInFilename(bool $enabled): void
    {
        $GLOBALS['TYPO3_CONF_VARS']['FE']['versionNumberInFilename'] = $enabled;
        $GLOBALS['TYPO3_CONF_VARS']['BE']['versionNumberInFilename'] = $enabled;
    }

    private function runCase(array $case): array
    {
        $case += ['request' => self::request(), 'layout' => 'classic', 'versionNumberInFilename' => false];
        $request = $this->createRequest($case['request']);
        if ($request !== null) {
            $GLOBALS['TYPO3_REQUEST'] = $request;
        } else {
            unset($GLOBALS['TYPO3_REQUEST']);
        }
        $this->setLayout($case['layout']);
        $this->setVersionNumberInFilename($case['versionNumberInFilename']);
        // Some cases provoke PHP warnings and deprecations on purpose; PHP carries on after them.
        set_error_handler(static fn(): bool => true, E_WARNING | E_DEPRECATED | E_USER_DEPRECATED);
        try {
            $result = match ($case['kind']) {
                'page' => $this->runPageCase($case, $request),
                'assets' => $this->runAssetsCase($case, $request),
                'resource' => $this->runResourceCase($case, $request),
                'metaTagRegistry' => $this->runMetaTagRegistryCase($case),
                'ordering' => $this->runOrderingCase($case),
                'pageTitle' => $this->runPageTitleCase($case),
            };
        } finally {
            restore_error_handler();
            $this->setLayout('classic');
            $this->setVersionNumberInFilename(false);
        }
        foreach (['ops', 'after', 'items', 'config', 'pageRecord', 'cache'] as $key) {
            if (isset($case[$key])) {
                $case[$key] = self::encode($case[$key]);
            }
        }
        return $case + ['result' => $result];
    }

    private function createRegistry(): MetaTagManagerRegistry
    {
        $registry = new MetaTagManagerRegistry();
        $registry->registerManager('html5', Html5MetaTagManager::class);
        $registry->registerManager('edge', EdgeMetaTagManager::class);
        $registry->registerManager('opengraph', OpenGraphMetaTagManager::class);
        $registry->registerManager('twitter', TwitterCardMetaTagManager::class);
        return $registry;
    }

    /**
     * @return array{PageRenderer, AssetCollector, MetaTagManagerRegistry, DirectiveHashCollection}
     */
    private function createPageRenderer(?AssetCollector $assetCollector = null): array
    {
        $assetCollector ??= new AssetCollector();
        $registry = $this->createRegistry();
        $hashes = new DirectiveHashCollection($this->get(ResourceHashCollection::class));
        $assetRenderer = new AssetRenderer(
            $assetCollector,
            $this->get(EventDispatcherInterface::class),
            $this->get(SystemResourcePublisherInterface::class),
            $this->get(SystemResourceFactory::class),
            $this->get(ResourceHashCollection::class),
            $hashes,
        );
        $pageRenderer = new PageRenderer(
            new Context(),
            $this->get('cache.assets'),
            $this->get(MarkerBasedTemplateService::class),
            $registry,
            $assetRenderer,
            $assetCollector,
            new RelativeCssPathFixer($this->get(SystemResourceFactory::class), $this->get(SystemResourcePublisherInterface::class)),
            $this->get(LanguageServiceFactory::class),
            $this->get(ResponseFactoryInterface::class),
            $this->get(StreamFactoryInterface::class),
            $this->get(IconRegistry::class),
            $this->get(SystemResourcePublisherInterface::class),
            $this->get(SystemResourceFactory::class),
            $this->get(ResourceHashCollection::class),
            $hashes,
        );
        return [$pageRenderer, $assetCollector, $registry, $hashes];
    }

    private function resolveArguments(array $arguments): array
    {
        foreach ($arguments as $name => $value) {
            if (is_array($value) && array_key_exists('@resource', $value)) {
                $arguments[$name] = $this->get(SystemResourceFactory::class)->createResource($value['@resource']);
            }
        }
        return $arguments;
    }

    private function apply(array $op, PageRenderer $pageRenderer, AssetCollector $assetCollector, MetaTagManagerRegistry $registry, ?ServerRequestInterface $request, ?ConsumableNonce &$nonce): void
    {
        [$target, $method] = $op;
        $arguments = $this->resolveArguments($op[2] ?? []);
        switch ($target) {
            case 'page':
                match ($method) {
                    'setLanguage' => $pageRenderer->setLanguage(new Locale($arguments['locale']), $request),
                    'setDocType' => $pageRenderer->setDocType(constant(DocType::class . '::' . $arguments['docType']), $request),
                    'setNonce' => $pageRenderer->setNonce($nonce = ($arguments['nonce'] === null ? null : new ConsumableNonce($arguments['nonce']))),
                    default => $pageRenderer->{$method}(...$arguments),
                };
                return;
            case 'js':
                $renderer = $pageRenderer->getJavaScriptRenderer();
                if ($method === 'addJavaScriptModuleInstruction') {
                    $instruction = isset($arguments['flags'])
                        ? new JavaScriptModuleInstruction($arguments['name'], $arguments['flags'])
                        : JavaScriptModuleInstruction::create($arguments['name'], $arguments['exportName'] ?? null);
                    foreach ($arguments['items'] ?? [] as $item) {
                        $type = array_shift($item);
                        $instruction->{$type}(...$item);
                    }
                    if (isset($arguments['addFlags'])) {
                        $instruction->addFlags(...$arguments['addFlags']);
                    }
                    $renderer->addJavaScriptModuleInstruction($instruction);
                    return;
                }
                $renderer->{$method}(...$arguments);
                return;
            case 'assets':
                $assetCollector->{$method}(...$arguments);
                return;
            case 'meta':
                match ($method) {
                    'registerManager', 'removeAllManagers' => $registry->{$method}(...$arguments),
                    'removeAllProperties' => $registry->getManagerForProperty($arguments['property'])->removeAllProperties(),
                    default => $registry->getManagerForProperty($arguments['property'])->{$method}(...$arguments),
                };
                return;
        }
        throw new \LogicException('Unknown op target ' . $target, 1765400000);
    }

    private function runPageCase(array $case, ?ServerRequestInterface $request): array
    {
        $case += ['nonce' => null, 'mode' => 'render', 'after' => []];
        [$pageRenderer, $assetCollector, $registry, $hashes] = $this->createPageRenderer();
        $nonce = $case['nonce'] === null ? null : new ConsumableNonce($case['nonce']);
        $pageRenderer->setNonce($nonce);
        $result = [];
        $step = 'ops';
        try {
            foreach ($case['ops'] as $op) {
                $this->apply($op, $pageRenderer, $assetCollector, $registry, $request, $nonce);
            }
            $step = 'render';
            switch ($case['mode']) {
                case 'render':
                    $result['html'] = $pageRenderer->render($request);
                    break;
                case 'frontend':
                    $result['html'] = $pageRenderer->renderFrontendPage($request);
                    break;
                case 'twice':
                    $result['html'] = $pageRenderer->render($request);
                    $step = 'after';
                    foreach ($case['after'] as $op) {
                        $this->apply($op, $pageRenderer, $assetCollector, $registry, $request, $nonce);
                    }
                    $step = 'render2';
                    $result['html2'] = $pageRenderer->render($request);
                    break;
                case 'uncached':
                    $result['html'] = $pageRenderer->renderPageWithUncachedObjects(self::HASH);
                    $step = 'after';
                    foreach ($case['after'] as $op) {
                        $this->apply($op, $pageRenderer, $assetCollector, $registry, $request, $nonce);
                    }
                    $step = 'render2';
                    $result['html2'] = $pageRenderer->renderJavaScriptAndCssForProcessingOfUncachedContentObjects($request, $result['html'], self::HASH);
                    break;
                case 'state':
                    $state = unserialize(serialize($pageRenderer->getState()), ['allowed_classes' => [Locale::class]]);
                    $assetState = unserialize(serialize($assetCollector->getState()));
                    $restoredCollector = new AssetCollector();
                    $restoredCollector->updateState($assetState);
                    [$restored, $restoredCollector, $restoredRegistry, $hashes] = $this->createPageRenderer($restoredCollector);
                    $restored->updateState($state);
                    $restored->setNonce($nonce);
                    $step = 'after';
                    foreach ($case['after'] as $op) {
                        $this->apply($op, $restored, $restoredCollector, $restoredRegistry, $request, $nonce);
                    }
                    $step = 'render2';
                    $result['html'] = $restored->render($request);
                    break;
            }
        } catch (\Throwable $e) {
            $result['exception'] = self::exception($e);
            $result['step'] = $step;
        }
        $result['nonce'] = self::nonceCounts($nonce);
        $result['hashes'] = $hashes->jsonSerialize();
        return $result;
    }

    private function runAssetsCase(array $case, ?ServerRequestInterface $request): array
    {
        $case += ['nonce' => null, 'endingSlash' => ''];
        [, $assetCollector, , $hashes] = $this->createPageRenderer();
        $assetRenderer = new AssetRenderer(
            $assetCollector,
            $this->get(EventDispatcherInterface::class),
            $this->get(SystemResourcePublisherInterface::class),
            $this->get(SystemResourceFactory::class),
            $this->get(ResourceHashCollection::class),
            $hashes,
        );
        $nonce = $case['nonce'] === null ? null : new ConsumableNonce($case['nonce']);
        foreach ($case['ops'] as [$method, $arguments]) {
            $assetCollector->{$method}(...$arguments);
        }
        $result = [];
        $calls = [
            'inlineJavaScript' => fn(bool $priority) => $assetRenderer->renderInlineJavaScript($priority, $nonce),
            'javaScript' => fn(bool $priority) => $assetRenderer->renderJavaScript($priority, $nonce),
            'inlineStyleSheets' => fn(bool $priority) => $assetRenderer->renderInlineStyleSheets($priority, $nonce),
            'styleSheets' => fn(bool $priority) => $assetRenderer->renderStyleSheets($priority, $case['endingSlash'], $nonce),
        ];
        foreach ($calls as $name => $call) {
            foreach ([false, true] as $priority) {
                try {
                    $result[$name][] = ['html' => $call($priority)];
                } catch (\Throwable $e) {
                    $result[$name][] = ['exception' => self::exception($e)];
                }
            }
        }
        $result['media'] = self::encode($assetCollector->getMedia());
        $result['javaScriptModules'] = $assetCollector->getJavaScriptModules();
        $result['has'] = [
            'javaScript' => $assetCollector->hasJavaScript('file1'),
            'inlineJavaScript' => $assetCollector->hasInlineJavaScript('identifier_1'),
            'styleSheet' => $assetCollector->hasStyleSheet('file1'),
            'inlineStyleSheet' => $assetCollector->hasInlineStyleSheet('identifier_1'),
            'media' => $assetCollector->hasMedia('fileadmin/foo.png'),
        ];
        $result['nonce'] = self::nonceCounts($nonce);
        $result['hashes'] = $hashes->jsonSerialize();
        return $result;
    }

    private function runResourceCase(array $case, ?ServerRequestInterface $request): array
    {
        $factory = $this->get(SystemResourceFactory::class);
        $publisher = $this->get(SystemResourcePublisherInterface::class);
        $result = [];
        try {
            $resource = $factory->createResource($case['identifier']);
            $result['resource'] = ['string' => (string)$resource, 'class' => (new \ReflectionClass($resource))->getShortName()];
        } catch (\Throwable $e) {
            $result['resource'] = ['exception' => self::exception($e)];
        }
        try {
            $options = $case['options'] === null ? null : new UriGenerationOptions(...$case['options']);
            $result['uri'] = ['string' => (string)$publisher->generateUri($factory->createPublicResource($case['identifier']), $request, $options)];
        } catch (\Throwable $e) {
            $result['uri'] = ['exception' => self::exception($e)];
        }
        if (!str_contains($case['identifier'], '//') && !str_starts_with($case['identifier'], 'URI:')) {
            try {
                $result['hash'] = ['string' => $this->get(ResourceHashCollection::class)->fetchResourceHash($case['identifier'])?->export()];
            } catch (\Throwable $e) {
                $result['hash'] = ['exception' => self::exception($e)];
            }
        }
        return $result;
    }

    private function runMetaTagRegistryCase(array $case): array
    {
        $registry = new MetaTagManagerRegistry();
        try {
            foreach ($case['registrations'] as $registration) {
                $registry->registerManager(...$registration);
            }
            $managers = [];
            foreach ($registry->getAllManagers() as $name => $manager) {
                $managers[] = [(string)$name, get_class($manager)];
            }
            $properties = [];
            foreach ($case['properties'] as $property) {
                $properties[] = get_class($registry->getManagerForProperty($property));
            }
            return ['managers' => $managers, 'properties' => $properties];
        } catch (\Throwable $e) {
            return ['exception' => self::exception($e)];
        }
    }

    private function runOrderingCase(array $case): array
    {
        try {
            $ordered = $this->get(DependencyOrderingService::class)->orderByDependencies($case['items']);
            return ['order' => array_map(strval(...), array_keys($ordered))];
        } catch (\Throwable $e) {
            return ['exception' => self::exception($e)];
        }
    }

    private function runPageTitleCase(array $case): array
    {
        $case += ['recordTitle' => '', 'cache' => []];
        $typoScript = new FrontendTypoScript(new RootNode(), [], [], []);
        $typoScript->setConfigArray($case['config']);
        $pageInformation = new PageInformation();
        $pageInformation->setPageRecord($case['pageRecord']);
        $request = (new ServerRequest('https://www.example.com/'))
            ->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_FE)
            ->withAttribute('frontend.typoscript', $typoScript)
            ->withAttribute('frontend.page.information', $pageInformation);
        $this->get(RecordTitleProvider::class)->setTitle($case['recordTitle']);
        $manager = $this->get(PageTitleProviderManager::class);
        $manager->setPageTitleCache($case['cache']);
        try {
            return ['title' => $manager->getTitle($request), 'cache' => self::encode($manager->getPageTitleCache())];
        } catch (\Throwable $e) {
            return ['exception' => self::exception($e)];
        }
    }

    private static function request(string $sitePath = '/', ?array $typoScript = null, string $host = 'https://www.example.com'): array
    {
        return ['sitePath' => $sitePath, 'siteUrl' => $host . $sitePath, 'typoscript' => $typoScript];
    }

    private static function page(string $name, array $ops, array $extra = []): array
    {
        return ['kind' => 'page', 'name' => $name, 'ops' => $ops] + $extra;
    }

    private static function op(string $target, string $method, array $arguments = []): array
    {
        return [$target, $method, $arguments];
    }

    private static function p(string $method, array $arguments = []): array
    {
        return self::op('page', $method, $arguments);
    }

    private function caseDefinitions(): \Generator
    {
        yield from $this->upstreamPageRendererCases();
        yield from $this->docTypeCases();
        yield from $this->javaScriptFileCases();
        yield from $this->cssFileCases();
        yield from $this->inlineBlockCases();
        yield from $this->documentCases();
        yield from $this->metaTagCases();
        yield from $this->labelAndSettingCases();
        yield from $this->javaScriptModuleCases();
        yield from $this->renderModeCases();
        yield from $this->requestAndLayoutCases();
        yield from $this->assetCases();
        yield from $this->resourceCases();
        yield from $this->metaTagRegistryCases();
        yield from $this->orderingCases();
        yield from $this->pageTitleCases();
    }

    /**
     * The scenarios of core/Tests/Functional/Page/PageRendererTest with fixture files instead of
     * random names.
     */
    private function upstreamPageRendererCases(): \Generator
    {
        $this->labelRequests[] = ['EXT:core/Resources/Private/Language/locallang_core.xlf', 'en'];
        yield self::page('upstream main content', [
            self::p('setLanguage', ['locale' => 'en']),
            self::p('setXmlPrologAndDocType', ['xmlPrologAndDocType' => '<?xml version="1.0" encoding="utf-8" ?>']),
            self::p('setTitle', ['title' => 'aTitle-<&>']),
            self::p('setFavIcon', ['favIcon' => 'http://example.com/favicon.ico']),
            self::p('setMetaTag', ['type' => 'property', 'name' => 'og:type', 'content' => 'foobar']),
            self::p('setMetaTag', ['type' => 'name', 'name' => 'author', 'content' => 'husel']),
            self::p('setMetaTag', ['type' => 'name', 'name' => 'author', 'content' => 'foobar']),
            self::p('setMetaTag', ['type' => 'http-equiv', 'name' => 'refresh', 'content' => '5']),
            self::p('setMetaTag', ['type' => 'name', 'name' => 'DC.Author', 'content' => '<evil tag>']),
            self::p('setMetaTag', ['type' => 'property', 'name' => 'og:image', 'content' => '/path/to/image1.jpg', 'subProperties' => [], 'replace' => false]),
            self::p('setMetaTag', ['type' => 'property', 'name' => 'og:image', 'content' => '/path/to/image2.jpg', 'subProperties' => [], 'replace' => false]),
            self::p('setMetaTag', ['type' => 'NaMe', 'name' => 'randomTag', 'content' => 'foobar']),
            self::p('addInlineComment', ['comment' => 'comment-1']),
            self::p('addHeaderData', ['data' => '<tag method="private" name="test" />']),
            self::p('addJsLibrary', ['name' => 'test', 'file' => '/fileadmin/test.js', 'type' => 'text/javascript', 'forceOnTop' => false, 'allWrap' => 'wrapBeforeXwrapAfter', 'splitChar' => 'X']),
            self::p('addJsFile', ['file' => '/fileadmin/test.js', 'type' => 'text/javascript', 'forceOnTop' => false, 'allWrap' => 'wrapBeforeXwrapAfter', 'splitChar' => 'X']),
            self::p('addJsFile', ['file' => '/fileadmin/test2.js', 'type' => '', 'forceOnTop' => false, 'allWrap' => 'wrapBeforeXwrapAfter', 'splitChar' => 'X']),
            self::p('addJsInlineCode', ['name' => 'inline-1', 'block' => 'var x = "jsInline-1"']),
            self::p('addCssFile', ['file' => 'typo3temp/assets/css/oracle.css', 'rel' => 'stylesheet', 'media' => 'print', 'title' => '', 'forceOnTop' => false, 'allWrap' => 'wrapBeforeXwrapAfter', 'splitChar' => 'X']),
            self::p('addCssInlineBlock', ['name' => 'general2', 'block' => 'body {margin:20px;}']),
            self::p('addCssInlineBlock', ['name' => 'general3', 'block' => 'h1 {margin:20px;}', 'forceOnTop' => true]),
            self::p('setBodyContent', ['content' => 'ABCDE-body']),
        ], ['mode' => 'state']);
        yield self::page('upstream main content direct', [
            self::p('setLanguage', ['locale' => 'en']),
            self::p('setTitle', ['title' => 'aTitle']),
            self::p('addJsFile', ['file' => '/fileadmin/test.js', 'type' => 'text/javascript']),
            self::p('addCssFile', ['file' => 'typo3temp/assets/css/oracle.css', 'media' => 'print']),
            self::p('setBodyContent', ['content' => 'ABCDE-body']),
        ]);
        yield self::page('upstream footer values', [
            self::p('setLanguage', ['locale' => 'en']),
            self::p('enableMoveJsFromHeaderToFooter'),
            self::p('addFooterData', ['data' => '<tag method="private" name="test" />']),
            self::p('addJsFooterLibrary', ['name' => 'test', 'file' => '/fileadmin/test.js', 'type' => 'text/javascript', 'allWrap' => 'wrapBeforeXwrapAfter', 'splitChar' => 'X']),
            self::p('addJsFooterFile', ['file' => '/fileadmin/test.js', 'type' => 'text/javascript', 'allWrap' => 'wrapBeforeXwrapAfter', 'splitChar' => 'X']),
            self::p('addJsFooterInlineCode', ['name' => 'footer-inline', 'block' => 'var x = "jsFooterInline-1"']),
            self::p('addInlineLanguageLabel', ['key' => 'myKey', 'value' => 'myValue']),
            self::p('addInlineLanguageLabelArray', ['array' => ['myKeyArray1' => 'myValueArray1', 'myKeyArray2' => 'myValueArray2']]),
            self::p('addInlineLanguageLabelArray', ['array' => ['myKeyArray3' => 'myValueArray3']]),
            self::p('addInlineLanguageLabelFile', ['fileRef' => 'EXT:core/Resources/Private/Language/locallang_core.xlf', 'selectionPrefix' => 'labels.']),
            self::p('addInlineSetting', ['namespace' => 'myApp', 'key' => 'myKey', 'value' => 'myValue']),
            self::p('addInlineSettingArray', ['namespace' => 'myApp', 'array' => ['myKey1' => 'myValue1', 'myKey2' => 'myValue2']]),
            self::p('addInlineSettingArray', ['namespace' => 'myApp', 'array' => ['myKey3' => 'myValue3']]),
        ]);
        yield self::page('upstream nonce hint', [
            self::p('setLanguage', ['locale' => 'en']),
            self::p('setApplyNonceHint', ['applyNonceHint' => true]),
        ], ['nonce' => self::NONCE]);
        yield self::page('upstream nomodule', [
            self::p('addJsFooterLibrary', ['name' => 'test', 'file' => '/fileadmin/test.js', 'type' => 'text/javascript', 'nomodule' => true]),
            self::p('addJsLibrary', ['name' => 'test2', 'file' => '/fileadmin/test2.js', 'type' => 'text/javascript', 'nomodule' => true]),
            self::p('addJsFile', ['file' => '/fileadmin/test.js', 'type' => 'text/javascript', 'nomodule' => true]),
            self::p('addJsFooterFile', ['file' => '/fileadmin/test2.js', 'type' => 'text/javascript', 'nomodule' => true]),
        ]);
        yield self::page('upstream data attributes in script tags', [
            self::p('addJsFooterLibrary', ['name' => 'test', 'file' => '/fileadmin/test.js', 'tagAttributes' => ['type' => 'text/javascript', 'data-foo' => 'JsFooterLibrary', 'data-bar' => 'baz']]),
            self::p('addJsLibrary', ['name' => 'test2', 'file' => '/fileadmin/test2.js', 'type' => 'text/javascript', 'tagAttributes' => ['data-foo' => 'JsLibrary', 'data-bar' => 'baz']]),
            self::p('addJsFile', ['file' => '/fileadmin/test.js', 'type' => 'text/javascript', 'tagAttributes' => ['data-foo' => 'JsFile', 'data-bar' => 'baz']]),
            self::p('addJsFooterFile', ['file' => '/fileadmin/test2.js', 'type' => 'text/javascript', 'tagAttributes' => ['data-foo' => 'JsFooterFile', 'data-bar' => 'baz']]),
        ]);
        yield self::page('upstream data attributes in css tags', [
            self::p('addCssFile', ['file' => '/fileadmin/test.css', 'tagAttributes' => ['data-foo' => 'CssFile', 'data-bar' => 'baz']]),
            self::p('addCssLibrary', ['file' => '/fileadmin/test.css', 'tagAttributes' => ['data-foo' => 'CssLibrary', 'data-bar' => 'baz']]),
        ]);
        yield self::page('upstream CDATA based on doc type', [
            self::p('addCssInlineBlock', ['name' => 'css-1', 'block' => 'body {margin:20px;}']),
            self::p('addJsInlineCode', ['name' => 'js-1', 'block' => 'var x = "jsInline-1"']),
        ], ['mode' => 'twice', 'after' => [
            self::p('addCssInlineBlock', ['name' => 'css-2', 'block' => 'body {margin:20px;}']),
            self::p('addJsInlineCode', ['name' => 'js-2', 'block' => 'var x = "jsInline-2"']),
            self::p('setDocType', ['docType' => 'none']),
        ]]);
        $this->labelRequests[] = [self::UPSTREAM_LABELS, 'en'];
        foreach (UpstreamPageRendererTest::loadJavaScriptLanguageStringsAddsProcessesLabelsToInlineLanguageLabelsDataProvider() as $name => [$fileRef, $selectionPrefix, $strip]) {
            yield self::page('upstream labels ' . $name, [
                self::p('addInlineLanguageLabelFile', ['fileRef' => $fileRef, 'selectionPrefix' => $selectionPrefix, 'stripFromSelectionName' => $strip]),
            ]);
        }
    }

    private function docTypeCases(): \Generator
    {
        foreach (['html5', 'xhtmlStrict', 'xhtml11', 'xhtmlTransitional', 'xhtmlBasic', 'xhtmlRdfa10', 'none'] as $docType) {
            foreach (['en', 'de-DE', 'ar', 'he_IL', 'fa'] as $locale) {
                yield self::page('doc type ' . $docType . ' ' . $locale, [
                    self::p('setLanguage', ['locale' => $locale]),
                    self::p('setDocType', ['docType' => $docType]),
                    self::p('setTitle', ['title' => 'Doc type']),
                    self::p('setFavIcon', ['favIcon' => '/favicon.ico']),
                    self::p('setIconMimeType', ['iconMimeType' => ' type="image/x-icon"']),
                    self::p('setMetaTag', ['type' => 'name', 'name' => 'description', 'content' => 'A description']),
                    self::p('setMetaTag', ['type' => 'property', 'name' => 'og:image', 'content' => '/i.png', 'subProperties' => ['width' => '100', 'alt' => 'Alt']]),
                    self::p('addCssFile', ['file' => self::EXT . 'Css/other.css']),
                    self::p('addCssFile', ['file' => self::EXT . 'Css/fonts/fonts.css', 'inline' => true]),
                    self::p('addCssInlineBlock', ['name' => 'block', 'block' => 'p{}']),
                    self::p('addJsFile', ['file' => self::EXT . 'JavaScript/main.js', 'type' => null]),
                    self::p('addJsInlineCode', ['name' => 'inline', 'block' => 'var a = 1;']),
                    self::p('addJsInlineCode', ['name' => 'inline-csp', 'block' => 'var b = 2;', 'csp' => true]),
                    self::p('addInlineSetting', ['namespace' => 'ns', 'key' => 'k', 'value' => 'v']),
                    self::p('setBodyContent', ['content' => '<body>content</body>']),
                ], $docType === 'xhtmlStrict' ? ['nonce' => self::NONCE] : []);
            }
        }
        yield self::page('doc type set before language', [
            self::p('setDocType', ['docType' => 'xhtmlStrict']),
            self::p('setLanguage', ['locale' => 'ar']),
            self::p('setHtmlTag', ['htmlTag' => '<html custom>']),
        ]);
        yield self::page('html tag after doc type', [
            self::p('setLanguage', ['locale' => 'ar']),
            self::p('setHtmlTag', ['htmlTag' => '<html custom>']),
            self::p('setDocType', ['docType' => 'html5']),
        ]);
        yield self::page('html tag kept for xhtml', [
            self::p('setHtmlTag', ['htmlTag' => '<html custom>']),
            self::p('setDocType', ['docType' => 'xhtml11']),
            self::p('setLanguage', ['locale' => 'de']),
        ]);
    }

    private function javaScriptFileCases(): \Generator
    {
        $variants = [
            'defaults' => [],
            'type null' => ['type' => null],
            'type module' => ['type' => 'module'],
            'type zero' => ['type' => '0'],
            'async defer nomodule' => ['async' => true, 'defer' => true, 'nomodule' => true],
            'truthy strings' => ['async' => 'yes', 'defer' => '0', 'nomodule' => 1],
            'integrity valid' => ['integrity' => self::VALID_SHA384],
            'integrity invalid with crossorigin' => ['integrity' => '4711', 'crossorigin' => 'example.com'],
            'integrity auto' => ['integrity' => 'auto'],
            'crossorigin only' => ['crossorigin' => 'use-credentials'],
            'force on top' => ['forceOnTop' => true],
            'all wrap pipe' => ['allWrap' => '<!--[if IE]>|<![endif]-->'],
            'all wrap custom split' => ['allWrap' => 'beforeXafter', 'splitChar' => 'X'],
            'all wrap empty split' => ['allWrap' => 'before|after', 'splitChar' => ''],
            'all wrap zero split' => ['allWrap' => 'before|after', 'splitChar' => '0'],
            'all wrap without split' => ['allWrap' => 'beforeOnly'],
            'all wrap zero' => ['allWrap' => '0'],
            'tag attributes' => ['tagAttributes' => ['data-Foo' => 'a"b', 'SRC' => 'override', 'src' => 'second', 'empty' => '', 'async' => 'custom']],
            'tag attributes numeric' => ['tagAttributes' => [0 => 'zero', 'data-x' => 'y']],
        ];
        $files = [
            'extension' => self::EXT . 'JavaScript/main.js',
            'fileadmin' => 'fileadmin/test.js',
            'url' => 'https://cdn.example.com/lib.js?v=1&x=2',
        ];
        foreach (['addJsLibrary', 'addJsFooterLibrary', 'addJsFile', 'addJsFooterFile'] as $method) {
            $library = str_contains($method, 'Library');
            foreach ($variants as $variantName => $arguments) {
                foreach ($files as $fileName => $file) {
                    if ($fileName !== 'extension' && !in_array($variantName, ['defaults', 'integrity valid', 'integrity invalid with crossorigin', 'force on top'], true)) {
                        continue;
                    }
                    if ($fileName === 'url' && $variantName === 'integrity auto') {
                        continue;
                    }
                    $call = ($library ? ['name' => 'Lib'] : []) + ['file' => $file] + $arguments;
                    $other = ($library ? ['name' => 'Other'] : []) + ['file' => 'fileadmin/test2.js'];
                    yield self::page('js ' . $method . ' ' . $variantName . ' ' . $fileName, [
                        self::p($method, $other),
                        self::p($method, $call),
                    ]);
                }
            }
            yield self::page('js ' . $method . ' as resource object', [
                self::p($method, ($library ? ['name' => 'Lib'] : []) + ['file' => ['@resource' => self::EXT . 'JavaScript/main.js'], 'type' => null]),
                self::p($method, ($library ? ['name' => 'Uri'] : []) + ['file' => ['@resource' => 'https://cdn.example.com/x.js'], 'integrity' => self::VALID_SHA384]),
            ]);
            yield self::page('js ' . $method . ' with nonce and xhtml', [
                self::p('setDocType', ['docType' => 'xhtmlTransitional']),
                self::p($method, ($library ? ['name' => 'Lib'] : []) + ['file' => self::EXT . 'JavaScript/main.js', 'type' => null, 'async' => true]),
            ], ['nonce' => self::NONCE]);
            yield self::page('js ' . $method . ' duplicates', [
                self::p($method, ($library ? ['name' => 'Same'] : []) + ['file' => self::EXT . 'JavaScript/main.js']),
                self::p($method, ($library ? ['name' => 'SAME'] : []) + ['file' => self::EXT . 'JavaScript/main.js', 'async' => true]),
                self::p($method, ($library ? ['name' => 'Third'] : []) + ['file' => 'PKG:typo3tests/rust-oracle-page-renderer:Resources/Public/JavaScript/main.js', 'defer' => true]),
            ]);
            yield self::page('js ' . $method . ' moved to footer', [
                self::p('enableMoveJsFromHeaderToFooter'),
                self::p('addJsLibrary', ['name' => 'HeadLib', 'file' => 'fileadmin/test.js']),
                self::p('addJsFile', ['file' => 'fileadmin/test2.js']),
                self::p('addJsInlineCode', ['name' => 'head', 'block' => 'var head;']),
                self::p($method, ($library ? ['name' => 'Lib'] : []) + ['file' => self::EXT . 'JavaScript/main.js', 'forceOnTop' => true]),
                self::p('addJsFooterInlineCode', ['name' => 'foot', 'block' => 'var foot;']),
            ]);
            foreach (['missing extension file' => self::EXT . 'JavaScript/missing.js', 'unknown extension' => 'EXT:unknown_ext/x.js', 'relative missing' => 'fileadmin/missing.js', 'absolute project path' => '__PROJECT__/fileadmin/test.js', 'typo3conf path' => 'typo3conf/ext/rust_oracle_page_renderer/Resources/Public/JavaScript/main.js', 'private resource' => 'EXT:rust_oracle_page_renderer/Resources/Private/Templates/PageRenderer.html', 'scheme relative' => '//cdn.example.com/a.js', 'ftp' => 'ftp://example.com/a.js', 'URI relative' => 'URI:/static/x.js', 'FAL' => 'FAL:1:/test.js', 'FAL missing' => 'FAL:1:/nope.js', 'FAL invalid storage' => 'FAL:x:/test.js', 'too many colons' => 'PKG:core:a:b'] as $fileName => $file) {
                $file = str_replace('__PROJECT__', Environment::getProjectPath(), $file);
                yield self::page('js ' . $method . ' ' . $fileName, [
                    self::p($method, ($library ? ['name' => 'Lib'] : []) + ['file' => $file]),
                ]);
            }
        }
    }

    private function cssFileCases(): \Generator
    {
        $variants = [
            'defaults' => [],
            'rel and media empty' => ['rel' => '', 'media' => ''],
            'alternate with title' => ['rel' => 'alternate stylesheet', 'media' => 'print', 'title' => 'Dummy'],
            'zero strings' => ['rel' => '0', 'media' => '0', 'title' => '0'],
            'integrity valid' => ['integrity' => self::VALID_SHA384],
            'integrity invalid with crossorigin' => ['integrity' => '4711', 'crossorigin' => 'example.com'],
            'integrity auto' => ['integrity' => 'auto'],
            'force on top' => ['forceOnTop' => true],
            'all wrap' => ['allWrap' => '<!--[if IE]>|<![endif]-->'],
            'all wrap custom split' => ['allWrap' => 'beforeXafter', 'splitChar' => 'X'],
            'all wrap without split' => ['allWrap' => 'beforeOnly'],
            'tag attributes' => ['tagAttributes' => ['data-Foo' => 'a&b', 'HREF' => 'override', 'media' => 'screen', 'blank' => '']],
            'inline' => ['inline' => true],
            'inline with attributes' => ['inline' => true, 'media' => 'print', 'title' => 'T', 'tagAttributes' => ['data-x' => 'y', 'nonce' => 'own']],
            'inline wrapped' => ['inline' => true, 'allWrap' => '<!-- | -->'],
        ];
        $files = [
            'extension' => self::EXT . 'Css/main.css',
            'fileadmin' => 'fileadmin/test.css',
            'fileadmin inline' => 'fileadmin/inline.css',
            'fileadmin space' => 'fileadmin/sub dir/my file.css',
            'typo3temp' => 'typo3temp/assets/css/inline.css',
            'url' => 'https://cdn.example.com/lib.css',
            'custom asset folder' => 'EXT:rust_oracle_page_renderer/Resources/Assets/asset.css',
            'public file definition' => 'EXT:rust_oracle_page_renderer/Resources/Single/single.css',
            'missing extension file' => self::EXT . 'Css/missing.css',
        ];
        foreach (['addCssFile', 'addCssLibrary'] as $method) {
            foreach ($variants as $variantName => $arguments) {
                foreach ($files as $fileName => $file) {
                    $inline = $arguments['inline'] ?? false;
                    if ($fileName !== 'extension' && !$inline && !in_array($variantName, ['defaults', 'integrity auto'], true)) {
                        continue;
                    }
                    if ($inline && $variantName !== 'inline' && $fileName !== 'extension') {
                        continue;
                    }
                    if ($fileName === 'url' && $variantName === 'integrity auto') {
                        continue;
                    }
                    yield self::page('css ' . $method . ' ' . $variantName . ' ' . $fileName, [
                        self::p($method, ['file' => 'fileadmin/test.css']),
                        self::p($method, ['file' => $file] + $arguments),
                    ]);
                }
            }
            foreach ([['html5', null], ['xhtmlStrict', null], ['html5', self::NONCE], ['xhtml11', self::NONCE]] as [$docType, $nonce]) {
                yield self::page('css ' . $method . ' ' . $docType . ($nonce ? ' with nonce' : ''), [
                    self::p('setDocType', ['docType' => $docType]),
                    self::p($method, ['file' => self::EXT . 'Css/other.css', 'integrity' => self::VALID_SHA384]),
                    self::p($method, ['file' => self::EXT . 'Css/main.css', 'inline' => true]),
                    self::p('addCssInlineBlock', ['name' => 'csp', 'block' => '.a{}', 'csp' => true]),
                ], $nonce ? ['nonce' => $nonce] : []);
            }
            yield self::page('css ' . $method . ' broken inline', [
                self::p($method, ['file' => 'fileadmin/broken.css', 'inline' => true]),
            ]);
            yield self::page('css ' . $method . ' resource objects', [
                self::p($method, ['file' => ['@resource' => self::EXT . 'Css/other.css']]),
                self::p($method, ['file' => ['@resource' => 'fileadmin/test.css'], 'integrity' => 'auto']),
                self::p($method, ['file' => ['@resource' => 'URI:/styles/relative.css']]),
            ]);
            yield self::page('css ' . $method . ' with site path', [
                self::p($method, ['file' => self::EXT . 'Css/main.css', 'inline' => true]),
                self::p($method, ['file' => 'fileadmin/test.css']),
            ], ['request' => self::request('/sub/')]);
        }
    }

    private function inlineBlockCases(): \Generator
    {
        foreach ([null, self::NONCE] as $nonce) {
            foreach (['html5', 'xhtmlStrict', 'none'] as $docType) {
                yield self::page('inline blocks ' . $docType . ($nonce ? ' with nonce' : ''), [
                    self::p('setDocType', ['docType' => $docType]),
                    self::p('addJsInlineCode', ['name' => 'a', 'block' => 'var a;']),
                    self::p('addJsInlineCode', ['name' => 'b<>', 'block' => 'var b;', 'forceOnTop' => true]),
                    self::p('addJsInlineCode', ['name' => 'c', 'block' => 'var c;', 'csp' => true]),
                    self::p('addJsInlineCode', ['name' => 'd', 'block' => 'var d;', 'forceOnTop' => true, 'csp' => true]),
                    self::p('addJsInlineCode', ['name' => 'a', 'block' => 'var duplicate;']),
                    self::p('addJsInlineCode', ['name' => 'empty', 'block' => '']),
                    self::p('addJsInlineCode', ['name' => 'zero', 'block' => '0']),
                    self::p('addJsFooterInlineCode', ['name' => 'f1', 'block' => 'var f1;']),
                    self::p('addJsFooterInlineCode', ['name' => 'f2', 'block' => 'var f2;', 'csp' => true, 'forceOnTop' => true]),
                    self::p('addJsFooterInlineCode', ['name' => 'f3', 'block' => 'var f3;', 'forceOnTop' => true]),
                    self::p('addJsFooterInlineCode', ['name' => 'a', 'block' => 'var footerDuplicate;']),
                    self::p('addCssInlineBlock', ['name' => 'x', 'block' => '.x{}']),
                    self::p('addCssInlineBlock', ['name' => 'y&', 'block' => '.y{}', 'forceOnTop' => true]),
                    self::p('addCssInlineBlock', ['name' => 'z', 'block' => '.z{}', 'csp' => true]),
                    self::p('addCssInlineBlock', ['name' => 'w', 'block' => '.w{}', 'csp' => true, 'forceOnTop' => true]),
                    self::p('addCssInlineBlock', ['name' => 'x', 'block' => '.dup{}']),
                    self::p('addCssInlineBlock', ['name' => 'e', 'block' => '0']),
                    self::p('addCssInlineBlock', ['name' => 7, 'block' => '.seven{}']),
                ], $nonce ? ['nonce' => $nonce] : []);
            }
        }
        yield self::page('inline blocks moved to footer', [
            self::p('enableMoveJsFromHeaderToFooter'),
            self::p('addJsInlineCode', ['name' => 'a', 'block' => 'var a;']),
            self::p('addJsInlineCode', ['name' => 'c', 'block' => 'var c;', 'csp' => true]),
            self::p('addJsFooterInlineCode', ['name' => 'f1', 'block' => 'var f1;']),
        ]);
        yield self::page('inline blocks moved to footer and back', [
            self::p('enableMoveJsFromHeaderToFooter'),
            self::p('disableMoveJsFromHeaderToFooter'),
            self::p('addJsInlineCode', ['name' => 'a', 'block' => 'var a;']),
        ]);
        yield self::page('only footer inline code moved', [
            self::p('enableMoveJsFromHeaderToFooter'),
            self::p('addJsFooterInlineCode', ['name' => 'f1', 'block' => 'var f1;']),
        ]);
    }

    private function documentCases(): \Generator
    {
        yield self::page('empty', []);
        yield self::page('empty frontend', [], ['mode' => 'frontend']);
        yield self::page('title with pipe and entities', [
            self::p('setTitle', ['title' => 'A | B & "C" <D> &amp;']),
        ]);
        yield self::page('title zero', [self::p('setTitle', ['title' => '0'])]);
        yield self::page('title marker injection', [
            self::p('setTitle', ['title' => '###META### ###BODY###']),
            self::p('addHeaderData', ['data' => '###FOOTERDATA###']),
            self::p('addFooterData', ['data' => 'footer ###TRAILING_SLASH_FOR_SELF_CLOSING_TAG###']),
            self::p('setBodyContent', ['content' => '<body>###TITLE### ###XMLPROLOG_DOCTYPE### ###TRAILING_SLASH_FOR_SELF_CLOSING_TAG###</body>']),
            self::p('setDocType', ['docType' => 'xhtml11']),
        ]);
        yield self::page('inline comments', [
            self::p('addInlineComment', ['comment' => "\tFirst comment\n"]),
            self::p('addInlineComment', ['comment' => 'second']),
            self::p('addInlineComment', ['comment' => 'second']),
            self::p('addHeaderData', ['data' => '<meta name="x">']),
            self::p('addHeaderData', ['data' => '<meta name="x">']),
            self::p('addHeaderData', ['data' => '  <link rel="preload">  ']),
            self::p('addFooterData', ['data' => '<script>footer()</script>']),
            self::p('addFooterData', ['data' => '']),
            self::p('addFooterData', ['data' => '<!-- end -->']),
        ]);
        yield self::page('body content concatenated and trimmed', [
            self::p('addBodyContent', ['content' => "\n<body>"]),
            self::p('addBodyContent', ['content' => "\ncontent\n"]),
            self::p('addBodyContent', ['content' => "</body>\n\n"]),
        ]);
        yield self::page('body content set after add', [
            self::p('addBodyContent', ['content' => 'first']),
            self::p('setBodyContent', ['content' => 'second']),
            self::p('addBodyContent', ['content' => 'third']),
        ]);
        yield self::page('xml prolog and tags', [
            self::p('setXmlPrologAndDocType', ['xmlPrologAndDocType' => "<?xml version=\"1.0\"?>\n<!DOCTYPE html>"]),
            self::p('setHtmlTag', ['htmlTag' => '<html lang="x" class="no-js">']),
            self::p('setHeadTag', ['headTag' => '<head prefix="og: http://ogp.me/ns#">']),
        ]);
        yield self::page('doc type resets prolog', [
            self::p('setXmlPrologAndDocType', ['xmlPrologAndDocType' => '<?xml version="1.0"?>']),
            self::p('setDocType', ['docType' => 'xhtmlBasic']),
        ]);
        yield self::page('favicon html5', [
            self::p('setFavIcon', ['favIcon' => '/favicon.ico?x=1&y="2"']),
            self::p('setIconMimeType', ['iconMimeType' => ' type="image/vnd.microsoft.icon"']),
        ]);
        yield self::page('favicon xhtml', [
            self::p('setDocType', ['docType' => 'xhtml11']),
            self::p('setFavIcon', ['favIcon' => '/favicon.ico']),
        ]);
        yield self::page('favicon xhtml then html5', [
            self::p('setFavIcon', ['favIcon' => '/favicon.ico']),
        ], ['mode' => 'twice', 'after' => [
            self::p('setDocType', ['docType' => 'xhtml11']),
            self::p('setFavIcon', ['favIcon' => '/favicon.ico']),
        ]]);
        foreach ([
            'extension template' => 'EXT:rust_oracle_page_renderer/Resources/Private/Templates/PageRenderer.html',
            'package template' => 'PKG:typo3tests/rust-oracle-page-renderer:Resources/Private/Templates/PageRenderer.html',
            'missing template' => 'EXT:rust_oracle_page_renderer/Resources/Private/Templates/Missing.html',
            'url template' => 'https://example.com/template.html',
            'fileadmin template' => 'fileadmin/test.css',
        ] as $name => $file) {
            yield self::page('template ' . $name, [
                self::p('setTemplateFile', ['file' => $file]),
                self::p('setTitle', ['title' => 'Custom']),
                self::p('addCssInlineBlock', ['name' => 'c', 'block' => '.c{}']),
                self::p('addJsFooterFile', ['file' => 'fileadmin/test.js']),
                self::p('addHeaderData', ['data' => '<!-- header -->']),
                self::p('setBodyContent', ['content' => '<body>custom</body>']),
            ]);
        }
        yield self::page('template reset after render', [
            self::p('setTemplateFile', ['file' => 'EXT:rust_oracle_page_renderer/Resources/Private/Templates/PageRenderer.html']),
        ], ['mode' => 'twice']);
        yield self::page('template invalid', [
            self::p('setTemplateFile', ['file' => 'EXT:unknown/x.html']),
        ]);
    }

    private function metaTagCases(): \Generator
    {
        foreach (UpstreamGenericMetaTagManagerTest::propertiesProvider() as $index => [$property]) {
            yield self::page('upstream generic meta tag ' . $index, [
                self::op('meta', 'removeAllManagers'),
                self::op('meta', 'registerManager', ['name' => 'generic', 'className' => GenericMetaTagManager::class]),
                self::op('meta', 'addProperty', ['property' => $property['property'], 'content' => $property['content'], 'subProperties' => (array)$property['subProperties'], 'replace' => $property['replace'], 'type' => $property['type']]),
            ]);
        }
        yield self::page('upstream generic render all', [
            self::op('meta', 'removeAllManagers'),
            self::op('meta', 'registerManager', ['name' => 'generic', 'className' => GenericMetaTagManager::class]),
            self::op('meta', 'addProperty', ['property' => 'description', 'content' => 'This is a description', 'subProperties' => [], 'replace' => false, 'type' => '']),
            self::op('meta', 'addProperty', ['property' => 'og:image', 'content' => '/path/to/image', 'subProperties' => ['width' => 400], 'replace' => false, 'type' => 'property']),
            self::op('meta', 'addProperty', ['property' => 'og:image:height', 'content' => '200', 'subProperties' => [], 'replace' => false, 'type' => 'property']),
            self::op('meta', 'addProperty', ['property' => 'twitter:card', 'content' => 'This is the Twitter card', 'subProperties' => [], 'replace' => false, 'type' => '']),
            self::op('meta', 'addProperty', ['property' => 'og:image', 'content' => '/path/to/image2', 'subProperties' => [], 'replace' => true, 'type' => 'property']),
            self::op('meta', 'removeProperty', ['property' => 'description', 'type' => '']),
            self::op('meta', 'addProperty', ['property' => 'description', 'content' => 'again', 'type' => 'NAME']),
        ]);
        yield self::page('generic ending slash', [
            self::op('meta', 'removeAllManagers'),
            self::op('meta', 'registerManager', ['name' => 'generic', 'className' => GenericMetaTagManager::class]),
            self::op('meta', 'addProperty', ['property' => 'description', 'content' => 'Description']),
            self::p('setDocType', ['docType' => 'xhtml11']),
        ]);
        $sequences = [
            'html5 replace and duplicates' => [
                ['name', 'description', 'one', [], true],
                ['name', 'description', 'two', [], false],
                ['name', 'keywords', 'a,b', [], true],
                ['NAME', 'Keywords', 'c,d', [], true],
                ['http-equiv', 'content-type', 'text/html', [], true],
                ['name', 'refresh', '5; url=/', [], true],
                ['property', 'robots', 'noindex', [], true],
                ['name', 'generator', 'Custom generator', [], true],
                ['name', 'x-ua-compatible', 'IE=edge', [], true],
                ['name', 'viewport', 'width=device-width', ['ignored' => 'x'], true],
            ],
            'opengraph sub properties' => [
                ['property', 'og:title', 'Title', [], true],
                ['property', 'og:image', '/a.png', ['width' => '100', 'height' => ['200', '300'], 'unknown' => 'x'], false],
                ['property', 'og:image', '/b.png', ['alt' => 'B'], false],
                ['property', 'og:image:width', '999', [], false],
                ['property', 'og:image:width', '1000', [], true],
                ['property', 'og:image:type', 'image/png', [], false],
                ['property', 'og:image:type', 'image/jpeg', [], false],
                ['property', 'og:locale', 'de_DE', [], true],
                ['property', 'og:locale:alternate', 'en_US', [], false],
                ['property', 'og:locale:alternate', 'fr_FR', [], false],
                ['property', 'og:locale:alternate', 'it_IT', [], true],
                ['property', 'og:title', 'Second', [], false],
                ['property', 'og:description', 'Desc "quoted" <tag>', [], true],
            ],
            'opengraph sub property before main' => [
                ['property', 'og:image:width', '100', [], true],
                ['property', 'og:image', '/a.png', [], true],
                ['property', 'og:image', '/b.png', [], true],
            ],
            'twitter' => [
                ['name', 'twitter:card', 'summary', [], true],
                ['name', 'twitter:site', '@typo3', ['id' => '123'], true],
                ['name', 'twitter:site:id', '456', [], true],
                ['name', 'twitter:app', 'App', ['name:iphone' => 'iApp', 'id:ipad' => '42'], true],
                ['name', 'twitter:app:url:googleplay', 'https://play', [], true],
                ['name', 'twitter:player', 'https://player', ['width' => 100, 'stream' => 's'], true],
                ['name', 'twitter:image', '/t.png', [], true],
                ['name', 'twitter:image:alt', 'Alt', [], false],
                ['name', 'twitter:image:alt', 'Alt 2', [], false],
            ],
            'generic fallbacks' => [
                ['name', 'DC.Title', 'Dublin', [], true],
                ['property', 'fb:app_id', '42', [], true],
                ['http-equiv', 'X-Custom', 'yes', [], true],
                ['name', 'fb:app_id', '43', ['sub' => 'value', 'num' => 5], false],
                ['property', 'fb:app_id', '44', [], false],
                ['name', 'og:unknown', 'generic', [], true],
                ['name', 'custom', '', [], true],
            ],
            'unknown type' => [
                ['name', 'description', 'ok', [], true],
                ['charset', 'utf-8', 'x', [], true],
            ],
        ];
        foreach ($sequences as $name => $tags) {
            foreach (['html5', 'xhtmlStrict'] as $docType) {
                $ops = [self::p('setDocType', ['docType' => $docType])];
                foreach ($tags as [$type, $tagName, $content, $subProperties, $replace]) {
                    $ops[] = self::p('setMetaTag', ['type' => $type, 'name' => $tagName, 'content' => $content, 'subProperties' => $subProperties, 'replace' => $replace]);
                }
                yield self::page('meta ' . $name . ' ' . $docType, $ops);
            }
        }
        yield self::page('meta manager rejects unknown property', [
            self::op('meta', 'addProperty', ['property' => 'og:nonexistent:thing', 'content' => 'x']),
            self::op('meta', 'removeAllManagers'),
            self::op('meta', 'registerManager', ['name' => 'opengraph', 'className' => OpenGraphMetaTagManager::class]),
            self::op('meta', 'addProperty', ['property' => 'og:image:foo', 'content' => 'x']),
        ]);
        yield self::page('meta registry emptied', [
            self::p('setMetaTag', ['type' => 'name', 'name' => 'description', 'content' => 'lost']),
            self::op('meta', 'removeAllManagers'),
            self::p('setMetaTag', ['type' => 'name', 'name' => 'keywords', 'content' => 'to temporary generic']),
        ]);
        yield self::page('meta registry reordered', [
            self::p('setMetaTag', ['type' => 'name', 'name' => 'description', 'content' => 'D']),
            self::p('setMetaTag', ['type' => 'property', 'name' => 'og:title', 'content' => 'T']),
            self::p('setMetaTag', ['type' => 'name', 'name' => 'custom', 'content' => 'C']),
            self::op('meta', 'registerManager', ['name' => 'opengraph', 'className' => OpenGraphMetaTagManager::class, 'before' => ['html5']]),
            self::op('meta', 'registerManager', ['name' => 'html5again', 'className' => Html5MetaTagManager::class, 'before' => [], 'after' => ['generic']]),
        ]);
        yield self::page('meta remove and remove all', [
            self::p('setMetaTag', ['type' => 'name', 'name' => 'description', 'content' => 'D']),
            self::p('setMetaTag', ['type' => 'name', 'name' => 'custom', 'content' => 'C']),
            self::p('setMetaTag', ['type' => 'property', 'name' => 'custom', 'content' => 'P']),
            self::op('meta', 'removeProperty', ['property' => 'custom', 'type' => 'property']),
            self::op('meta', 'removeProperty', ['property' => 'DESCRIPTION']),
            self::p('setMetaTag', ['type' => 'property', 'name' => 'og:title', 'content' => 'T']),
            self::op('meta', 'removeAllProperties', ['property' => 'og:title']),
        ]);
    }

    private function labelAndSettingCases(): \Generator
    {
        $this->labelRequests[] = [self::LABELS, 'en'];
        $this->labelRequests[] = [self::LABELS, 'de'];
        foreach (['en', 'de'] as $locale) {
            foreach ([['', ''], ['js.', ''], ['js.', 'js.'], ['', 'label'], ['nothing', '']] as [$prefix, $strip]) {
                yield self::page('label file ' . $locale . ' "' . $prefix . '" "' . $strip . '"', [
                    self::p('setLanguage', ['locale' => $locale]),
                    self::p('addInlineLanguageLabelFile', ['fileRef' => self::LABELS, 'selectionPrefix' => $prefix, 'stripFromSelectionName' => $strip]),
                    self::p('addInlineLanguageLabelFile', ['fileRef' => self::LABELS, 'selectionPrefix' => $prefix, 'stripFromSelectionName' => $strip]),
                ]);
            }
        }
        yield self::page('label file empty reference', [
            self::p('addInlineLanguageLabelFile', ['fileRef' => '']),
            self::p('addInlineLanguageLabel', ['key' => 'only', 'value' => 'label']),
        ]);
        yield self::page('labels merged', [
            self::p('addInlineLanguageLabel', ['key' => 'js.greeting', 'value' => 'overridden by file']),
            self::p('addInlineLanguageLabelFile', ['fileRef' => self::LABELS]),
            self::p('addInlineLanguageLabel', ['key' => 'late', 'value' => 'late']),
            self::p('addInlineLanguageLabelArray', ['array' => [5 => 'five', '7' => 'seven', 'x' => 'X']]),
            self::p('addInlineLanguageLabelArray', ['array' => [5 => 'renumbered']]),
            self::p('addInlineLanguageLabel', ['key' => 'unit', 'value' => [['source' => 'Source', 'target' => 'Target']]]),
            self::p('addInlineLanguageLabel', ['key' => 'unitSource', 'value' => [['source' => 'Only source'], ['source' => 'ignored']]]),
            self::p('addInlineLanguageLabel', ['key' => 'special', 'value' => "</script><script>alert('x')</script> & é"]),
        ]);
        yield self::page('settings', [
            self::p('addInlineSetting', ['namespace' => null, 'key' => 'top', 'value' => 'level']),
            self::p('addInlineSetting', ['namespace' => '', 'key' => 'empty', 'value' => true]),
            self::p('addInlineSetting', ['namespace' => 'a', 'key' => 'b', 'value' => 1]),
            self::p('addInlineSetting', ['namespace' => 'deep.nested.path', 'key' => 'k', 'value' => ['list' => [1, 2, 3], 'map' => ['x' => null, 'y' => 1.5]]]),
            self::p('addInlineSetting', ['namespace' => '.leading', 'key' => 'k', 'value' => 'leading dot']),
            self::p('addInlineSetting', ['namespace' => 'deep.nested', 'key' => 'other', 'value' => 'sibling']),
            self::p('addInlineSettingArray', ['namespace' => 'deep.nested', 'array' => ['merged' => 'yes', 'path' => 'replaced']]),
            self::p('addInlineSettingArray', ['namespace' => 'a', 'array' => [0 => 'zero', 'b' => 'overridden']]),
            self::p('addInlineSettingArray', ['namespace' => 'new.ns', 'array' => ['n' => 'v']]),
            self::p('addInlineSettingArray', ['namespace' => '', 'array' => ['top2' => '/slashes/ "quotes" <tags> ünï']]),
            self::p('addInlineSettingArray', ['namespace' => '0', 'array' => ['zeroNamespace' => 'top']]),
            self::p('addInlineSetting', ['namespace' => 'a', 'key' => '__proto__', 'value' => 'pollution']),
        ]);
        yield self::page('settings scalar overwritten by namespace', [
            self::p('addInlineSetting', ['namespace' => null, 'key' => 'scalar', 'value' => 'text']),
            self::p('addInlineSettingArray', ['namespace' => 'scalar', 'array' => ['now' => 'array']]),
            self::p('addInlineSetting', ['namespace' => null, 'key' => 'list', 'value' => ['a', 'b']]),
            self::p('addInlineSettingArray', ['namespace' => 'list', 'array' => ['c']]),
        ]);
        yield self::page('settings and labels with nonce xhtml', [
            self::p('setDocType', ['docType' => 'xhtmlStrict']),
            self::p('addInlineSetting', ['namespace' => 'TS', 'key' => 'k', 'value' => 'v']),
            self::p('addInlineLanguageLabel', ['key' => 'l', 'value' => 'L']),
        ], ['nonce' => self::NONCE]);
        yield self::page('settings moved to footer', [
            self::p('enableMoveJsFromHeaderToFooter'),
            self::p('addInlineSetting', ['namespace' => 'TS', 'key' => 'k', 'value' => 'v']),
        ]);
    }

    private function javaScriptModuleCases(): \Generator
    {
        $modules = [
            'main' => ['@oracle/main.js'],
            'recursive' => ['@oracle/app/app.js'],
            'nested recursive' => ['@oracle/app/Nested/deep.js'],
            'plain folder' => ['@oracle/plain/deep.js'],
            'excluded file still resolves by prefix' => ['@oracle/app/Excluded/excluded.js'],
            'dependency' => ['@oracle-two/entry.js'],
            'overridden bare' => ['shared'],
            'overridden in folder' => ['@oracle/app/override.js'],
            'bare' => ['oracle-bare'],
            'several' => ['@oracle/main.js', 'oracle-bare', '@oracle/main.js', '@oracle-two/entry.js'],
            'virtual' => ['@oracle/virtual/x.js'],
            'unresolvable' => ['@nope/x.js'],
        ];
        foreach ($modules as $name => $specifiers) {
            $ops = [];
            foreach ($specifiers as $specifier) {
                $ops[] = self::p('loadJavaScriptModule', ['specifier' => $specifier]);
            }
            yield self::page('module ' . $name, $ops);
            yield self::page('module ' . $name . ' with site path and nonce', $ops, ['request' => self::request('/sub/'), 'nonce' => self::NONCE]);
        }
        yield self::page('module from asset collector', [
            self::op('assets', 'addJavaScriptModule', ['identifier' => '@oracle/main.js']),
            self::op('assets', 'addJavaScriptModule', ['identifier' => '@oracle/app/app.js']),
            self::op('assets', 'addJavaScriptModule', ['identifier' => '@oracle/main.js']),
            self::p('loadJavaScriptModule', ['specifier' => 'oracle-bare']),
        ]);
        yield self::page('module moved to footer', [
            self::p('enableMoveJsFromHeaderToFooter'),
            self::p('loadJavaScriptModule', ['specifier' => '@oracle/main.js']),
            self::p('addInlineSetting', ['namespace' => 'x', 'key' => 'y', 'value' => 'z']),
        ]);
        yield self::page('module tagged imports', [
            self::op('js', 'includeTaggedImports', ['tag' => 'oracle']),
        ]);
        yield self::page('module tagged imports unknown', [
            self::op('js', 'includeTaggedImports', ['tag' => 'nothing']),
            self::p('loadJavaScriptModule', ['specifier' => '@oracle-two/entry.js']),
        ]);
        yield self::page('module instruction without import map', [
            self::op('js', 'addJavaScriptModuleInstruction', ['name' => '@oracle/main.js', 'flags' => 0]),
        ]);
        yield self::page('module instruction top window', [
            self::op('js', 'addJavaScriptModuleInstruction', ['name' => '@oracle/main.js', 'addFlags' => [JavaScriptModuleInstruction::FLAG_USE_TOP_WINDOW]]),
        ], ['nonce' => self::NONCE]);
        yield self::page('module instruction with items', [
            self::op('js', 'addJavaScriptModuleInstruction', ['name' => '@oracle/app/app.js', 'exportName' => 'App', 'items' => [
                ['assign', ['a' => 1, 'b' => ['c' => '<&>']]],
                ['invoke', 'init', 'x', 2, null],
                ['invoke', null],
                ['instance', 'arg', ['k' => "it's"]],
            ]]),
        ], ['nonce' => self::NONCE]);
        yield self::page('global assignments', [
            self::op('js', 'addGlobalAssignment', ['payload' => ['first' => ['a' => 1]]]),
            self::op('js', 'addGlobalAssignment', ['payload' => []]),
            self::op('js', 'addGlobalAssignment', ['payload' => ['first' => ['a' => 2, 'b' => 3], 'window' => ['fromWindow' => 'w', 'first' => ['c' => 4]], 'parent' => 'denied', 'document' => 'denied', 'globalThis' => 'denied']]),
            self::op('js', 'addGlobalAssignment', ['payload' => ['safe' => ['__proto__' => 'x', 'prototype' => 'y', 'constructor' => 'z', 'ok' => "quote'\"&<>"], 'list' => ['a', 'b']]]),
            self::op('js', 'addGlobalAssignment', ['payload' => ['list' => ['c']]]),
        ]);
        yield self::page('global assignments with nonce hint', [
            self::p('setApplyNonceHint', ['applyNonceHint' => true]),
            self::op('js', 'addGlobalAssignment', ['payload' => ['litNonce' => 'existing']]),
        ], ['nonce' => self::NONCE]);
        yield self::page('nonce hint without nonce', [
            self::p('setApplyNonceHint', ['applyNonceHint' => true]),
        ]);
        yield self::page('nonce reset by setNonce', [
            self::p('setNonce', ['nonce' => null]),
            self::p('addJsFile', ['file' => 'fileadmin/test.js']),
            self::p('addJsInlineCode', ['name' => 'c', 'block' => 'var c;', 'csp' => true]),
        ], ['nonce' => self::NONCE]);
    }

    private function renderModeCases(): \Generator
    {
        $ops = [
            self::p('setLanguage', ['locale' => 'de']),
            self::p('setTitle', ['title' => 'Cached title']),
            self::p('setMetaTag', ['type' => 'name', 'name' => 'description', 'content' => 'cached']),
            self::p('addCssFile', ['file' => self::EXT . 'Css/other.css']),
            self::p('addCssLibrary', ['file' => 'fileadmin/test.css']),
            self::p('addCssInlineBlock', ['name' => 'c', 'block' => '.c{}']),
            self::p('addJsLibrary', ['name' => 'l', 'file' => 'fileadmin/test.js']),
            self::p('addJsFile', ['file' => self::EXT . 'JavaScript/main.js']),
            self::p('addJsInlineCode', ['name' => 'i', 'block' => 'var i;']),
            self::p('addJsFooterLibrary', ['name' => 'fl', 'file' => 'fileadmin/test2.js']),
            self::p('addJsFooterFile', ['file' => 'https://cdn.example.com/f.js']),
            self::p('addJsFooterInlineCode', ['name' => 'fi', 'block' => 'var fi;']),
            self::p('addHeaderData', ['data' => '<!-- header -->']),
            self::p('addFooterData', ['data' => '<!-- footer -->']),
            self::p('addInlineComment', ['comment' => 'comment']),
            self::p('setFavIcon', ['favIcon' => '/favicon.ico']),
            self::p('addInlineSetting', ['namespace' => 'TS', 'key' => 'k', 'value' => 'v']),
            self::op('assets', 'addStyleSheet', ['identifier' => 'asset-css', 'source' => self::EXT . 'Css/other.css']),
            self::op('assets', 'addJavaScript', ['identifier' => 'asset-js', 'source' => 'fileadmin/test.js', 'attributes' => ['async' => 'async']]),
            self::p('addBodyContent', ['content' => "\n<body>\n<!--INT_SCRIPT.x-->\n</body>"]),
        ];
        $after = [
            self::p('setTitle', ['title' => 'Uncached title']),
            self::p('setMetaTag', ['type' => 'name', 'name' => 'keywords', 'content' => 'uncached']),
            self::p('addJsFooterInlineCode', ['name' => 'int', 'block' => 'var fromInt;']),
            self::p('addHeaderData', ['data' => '<!-- int header -->']),
            self::op('assets', 'addInlineJavaScript', ['identifier' => 'int-js', 'source' => 'var assetInt;']),
        ];
        foreach (['render', 'frontend', 'uncached', 'state', 'twice'] as $mode) {
            yield self::page('mode ' . $mode, $ops, ['mode' => $mode, 'after' => $after]);
            yield self::page('mode ' . $mode . ' with nonce and xhtml', [self::p('setDocType', ['docType' => 'xhtmlTransitional']), ...$ops], ['mode' => $mode, 'after' => $after, 'nonce' => self::NONCE]);
        }
        yield self::page('mode uncached empty', [], ['mode' => 'uncached']);
        yield self::page('mode state with modules', [
            self::p('loadJavaScriptModule', ['specifier' => '@oracle/main.js']),
            self::op('js', 'addJavaScriptModuleInstruction', ['name' => '@oracle-two/entry.js', 'addFlags' => [JavaScriptModuleInstruction::FLAG_USE_TOP_WINDOW]]),
            self::p('enableMoveJsFromHeaderToFooter'),
            self::p('setMetaTag', ['type' => 'property', 'name' => 'og:image', 'content' => '/a.png', 'subProperties' => ['width' => '1']]),
            self::p('addInlineLanguageLabelFile', ['fileRef' => self::LABELS]),
        ], ['mode' => 'state', 'after' => [
            self::p('loadJavaScriptModule', ['specifier' => 'oracle-bare']),
        ]]);
        yield self::page('mode twice resets everything', [
            self::p('setLanguage', ['locale' => 'ar']),
            self::p('setDocType', ['docType' => 'xhtml11']),
            self::p('setTitle', ['title' => 'First']),
            self::p('loadJavaScriptModule', ['specifier' => '@oracle/main.js']),
            self::p('addInlineLanguageLabel', ['key' => 'kept', 'value' => 'labels survive reset']),
            self::p('addInlineSetting', ['namespace' => 'kept', 'key' => 'k', 'value' => 'settings survive reset']),
            self::p('enableMoveJsFromHeaderToFooter'),
            self::p('setMetaTag', ['type' => 'name', 'name' => 'description', 'content' => 'meta survives reset']),
            self::p('setFavIcon', ['favIcon' => '/favicon.ico']),
            self::p('addInlineComment', ['comment' => 'comment']),
            self::p('setBodyContent', ['content' => 'body']),
            self::op('assets', 'addStyleSheet', ['identifier' => 'a', 'source' => 'fileadmin/test.css']),
        ], ['mode' => 'twice', 'after' => [
            self::p('addJsFile', ['file' => 'fileadmin/test.js']),
        ]]);
    }

    private function requestAndLayoutCases(): \Generator
    {
        $ops = [
            self::p('addCssFile', ['file' => self::EXT . 'Css/main.css', 'inline' => true]),
            self::p('addCssFile', ['file' => self::EXT . 'Css/other.css']),
            self::p('addCssLibrary', ['file' => 'EXT:rust_oracle_page_renderer/Resources/Assets/asset.css']),
            self::p('addCssFile', ['file' => 'typo3temp/assets/css/inline.css', 'inline' => true]),
            self::p('addCssFile', ['file' => 'fileadmin/inline.css', 'inline' => true]),
            self::p('addJsFile', ['file' => self::EXT . 'JavaScript/main.js', 'integrity' => 'auto']),
            self::p('addJsFooterFile', ['file' => 'fileadmin/test.js']),
            self::p('loadJavaScriptModule', ['specifier' => '@oracle-two/entry.js']),
            self::op('assets', 'addStyleSheet', ['identifier' => 'a', 'source' => 'EXT:rust_oracle_page_renderer/Resources/Single/single.css']),
            self::op('assets', 'addJavaScript', ['identifier' => 'b', 'source' => 'typo3temp/assets/css/oracle.css']),
            self::op('js', 'addJavaScriptModuleInstruction', ['name' => '@oracle/main.js', 'addFlags' => [JavaScriptModuleInstruction::FLAG_USE_TOP_WINDOW]]),
        ];
        $requests = [
            'site path' => self::request('/sub/'),
            'abs ref prefix' => self::request('/sub/', ['absRefPrefix' => '/cdn/']),
            'abs ref prefix auto' => self::request('/sub/', ['absRefPrefix' => 'auto']),
            'empty abs ref prefix' => self::request('/sub/', ['absRefPrefix' => '']),
            'force absolute urls' => self::request('/sub/', ['forceAbsoluteUrls' => '1'], 'https://example.org:8080'),
        ];
        foreach ($requests as $name => $request) {
            yield self::page('request ' . $name, $ops, ['request' => $request]);
        }
        yield self::page('composer layout', [$ops[0], $ops[1], $ops[2], $ops[5], $ops[7], $ops[8], $ops[10]], ['layout' => 'composer', 'request' => self::request('/sub/')]);
        yield self::page('composer layout missing public file', $ops, ['layout' => 'composer']);
        yield self::page('composer layout versioned', array_slice($ops, 0, 3), ['layout' => 'composer', 'versionNumberInFilename' => true]);
        yield self::page('versioned file names', $ops, ['versionNumberInFilename' => true]);
    }

    private function assetCases(): \Generator
    {
        $assetOps = static function (string $method, array $files): array {
            $ops = [];
            foreach ($files as [$identifier, $source, $attributes, $options]) {
                $ops[] = [$method, [$identifier, $source, $attributes, $options]];
            }
            return $ops;
        };
        foreach ([UpstreamAssetCollectorTest::filesDataProvider(), UpstreamAssetRendererTest::filesDataProvider()] as $index => $provider) {
            foreach ($provider as $name => ['files' => $files]) {
                yield ['kind' => 'assets', 'name' => 'upstream ' . $index . ' files ' . $name . ' css', 'ops' => $assetOps('addStyleSheet', $files)];
                yield ['kind' => 'assets', 'name' => 'upstream ' . $index . ' files ' . $name . ' js', 'ops' => $assetOps('addJavaScript', $files)];
            }
        }
        foreach ([UpstreamAssetCollectorTest::inlineDataProvider(), UpstreamAssetRendererTest::inlineDataProvider()] as $index => $provider) {
            foreach ($provider as $name => ['sources' => $sources]) {
                yield ['kind' => 'assets', 'name' => 'upstream ' . $index . ' inline ' . $name . ' css', 'ops' => $assetOps('addInlineStyleSheet', $sources)];
                yield ['kind' => 'assets', 'name' => 'upstream ' . $index . ' inline ' . $name . ' js', 'ops' => $assetOps('addInlineJavaScript', $sources)];
            }
        }
        foreach (UpstreamAssetCollectorTest::mediaDataProvider() as $name => ['images' => $images]) {
            $ops = [];
            foreach ($images as [$fileName, $information]) {
                $ops[] = ['addMedia', [$fileName, $information]];
            }
            yield ['kind' => 'assets', 'name' => 'upstream media ' . $name, 'ops' => $ops];
        }
        yield ['kind' => 'assets', 'name' => 'media filtering and removal', 'ops' => [
            ['addMedia', ['fileadmin/foo.png', ['a' => 1, 'b' => [1], 'c' => null, 'd' => 1.5, 'e' => true]]],
            ['addMedia', ['fileadmin/bar.png', ['x' => 'y']]],
            ['addMedia', ['fileadmin/bar.png', ['x' => '__UNSET']]],
            ['removeMedia', ['fileadmin/baz.png']],
        ]];
        $all = [
            ['addJavaScript', ['file1', self::EXT . 'JavaScript/main.js', ['async' => 'async', 'data-x' => '"q"'], ['priority' => true, 'csp' => true]]],
            ['addJavaScript', ['file2', 'fileadmin/test.js', ['defer' => true, 'nomodule' => false, 'empty' => ''], ['csp' => true]]],
            ['addJavaScript', ['file3', 'https://cdn.example.com/a.js', ['integrity' => self::VALID_SHA384, 'crossorigin' => 'anonymous'], []]],
            ['addJavaScript', ['file4', self::EXT . 'JavaScript/main.js', ['integrity' => 'invalid'], ['csp' => true]]],
            ['addInlineJavaScript', ['identifier_1', 'var a = "<b>";', ['type' => 'module'], ['priority' => true, 'csp' => true]]],
            ['addInlineJavaScript', ['identifier_2', 'var b;', [], ['csp' => false]]],
            ['addStyleSheet', ['file1', self::EXT . 'Css/other.css', ['media' => 'print', 'integrity' => 'auto'], ['priority' => true, 'csp' => true]]],
            ['addStyleSheet', ['file2', 'https://cdn.example.com/a.css', ['rel' => 'preload', 'integrity' => self::VALID_SHA384], []]],
            ['addStyleSheet', ['file3', 'fileadmin/test.css', ['integrity' => 'auto'], ['csp' => true]]],
            ['addStyleSheet', ['file4', 'typo3temp/assets/css/oracle.css', ['title' => 'T', 'disabled' => true], ['priority' => 1]]],
            ['addInlineStyleSheet', ['identifier_1', '.a{}', ['media' => 'screen'], ['priority' => true, 'csp' => true]]],
            ['addInlineStyleSheet', ['identifier_2', '.b{}', [], ['csp' => true]]],
        ];
        foreach ([[null, ''], [self::NONCE, ''], [self::NONCE, '/']] as [$nonce, $slash]) {
            yield ['kind' => 'assets', 'name' => 'all asset kinds ' . ($nonce ? 'nonce ' : '') . '"' . $slash . '"', 'ops' => $all, 'nonce' => $nonce, 'endingSlash' => $slash];
        }
        yield ['kind' => 'assets', 'name' => 'merged attributes and options', 'ops' => [
            ['addJavaScript', ['file1', 'fileadmin/test.js', ['a' => '1', 'nested' => ['x' => 'y']], ['priority' => true]]],
            ['addJavaScript', ['file1', 'fileadmin/test2.js', ['a' => '__UNSET', 'b' => '2', 'nested' => 'scalar'], ['priority' => false, 'extra' => 'x']]],
            ['addStyleSheet', ['file1', 'fileadmin/test.css', ['rel' => 'alternate stylesheet', 'href' => 'ignored'], []]],
            ['addStyleSheet', ['file1', 'fileadmin/test.css', [], ['priority' => '1']]],
            ['addInlineStyleSheet', ['identifier_1', '.x{}', [], []]],
            ['removeInlineStyleSheet', ['identifier_1']],
            ['addInlineJavaScript', ['identifier_1', 'a', [], []]],
            ['addInlineJavaScript', ['identifier_2', 'b', [], []]],
            ['removeInlineJavaScript', ['identifier_1']],
            ['addInlineJavaScript', ['identifier_1', 'c', [], []]],
            ['addJavaScriptModule', ['@oracle/main.js']],
            ['addJavaScriptModule', ['@oracle/app/app.js']],
            ['addJavaScriptModule', ['@oracle/main.js']],
        ]];
        yield ['kind' => 'assets', 'name' => 'removed assets', 'ops' => [
            ['addJavaScript', ['file1', 'fileadmin/test.js', [], []]],
            ['removeJavaScript', ['file1']],
            ['addStyleSheet', ['file1', 'fileadmin/test.css', [], []]],
            ['removeStyleSheet', ['file1']],
            ['removeStyleSheet', ['unknown']],
        ]];
        foreach (['missing file' => 'fileadmin/missing.css', 'unknown extension' => 'EXT:unknown/x.css', 'private resource' => 'EXT:rust_oracle_page_renderer/Resources/Private/Templates/PageRenderer.html', 'suspicious' => '"><script>alert(1)</script><x "', 'composer extension' => self::EXT . 'Css/other.css'] as $name => $source) {
            yield ['kind' => 'assets', 'name' => 'asset ' . $name, 'ops' => [
                ['addStyleSheet', ['file1', $source, [], []]],
                ['addJavaScript', ['file1', $source, [], []]],
            ], 'layout' => $name === 'composer extension' ? 'composer' : 'classic'];
        }
        yield ['kind' => 'assets', 'name' => 'asset version number in filename', 'ops' => [
            ['addStyleSheet', ['file1', self::EXT . 'Css/other.css', [], []]],
            ['addJavaScript', ['file1', 'typo3temp/assets/css/oracle.css', [], []]],
            ['addJavaScript', ['file2', 'fileadmin/test.js', [], []]],
        ], 'versionNumberInFilename' => true];
        foreach ([self::request('/sub/'), self::request('/', ['absRefPrefix' => '/prefix/']), self::request('/', ['absRefPrefix' => 'auto']), self::request('/', []), self::request('/sub/', ['forceAbsoluteUrls' => '1']), null] as $index => $request) {
            yield ['kind' => 'assets', 'name' => 'asset request variant ' . $index, 'ops' => [
                ['addStyleSheet', ['file1', self::EXT . 'Css/other.css', [], []]],
                ['addJavaScript', ['file1', 'fileadmin/test.js', [], []]],
                ['addJavaScript', ['file2', 'typo3temp/assets/css/oracle.css', [], []]],
            ], 'request' => $request];
        }
        yield self::page('assets in page', [
            self::op('assets', 'addStyleSheet', ['identifier' => 'prio', 'source' => self::EXT . 'Css/other.css', 'attributes' => [], 'options' => ['priority' => true]]),
            self::op('assets', 'addStyleSheet', ['identifier' => 'normal', 'source' => 'fileadmin/test.css']),
            self::op('assets', 'addInlineStyleSheet', ['identifier' => 'prio-inline', 'source' => '.p{}', 'attributes' => [], 'options' => ['priority' => true, 'csp' => true]]),
            self::op('assets', 'addInlineStyleSheet', ['identifier' => 'inline', 'source' => '.i{}']),
            self::op('assets', 'addJavaScript', ['identifier' => 'prio', 'source' => 'fileadmin/test.js', 'attributes' => [], 'options' => ['priority' => true, 'csp' => true]]),
            self::op('assets', 'addJavaScript', ['identifier' => 'normal', 'source' => 'fileadmin/test2.js']),
            self::op('assets', 'addInlineJavaScript', ['identifier' => 'prio-inline', 'source' => 'var p;', 'attributes' => [], 'options' => ['priority' => true]]),
            self::op('assets', 'addInlineJavaScript', ['identifier' => 'inline', 'source' => 'var i;', 'attributes' => [], 'options' => ['csp' => true]]),
            self::p('addCssLibrary', ['file' => 'fileadmin/test.css']),
            self::p('addJsFile', ['file' => 'fileadmin/test.js']),
            self::p('addJsInlineCode', ['name' => 'x', 'block' => 'var x;']),
        ], ['nonce' => self::NONCE]);
        yield self::page('assets in xhtml page moved to footer', [
            self::p('setDocType', ['docType' => 'xhtmlStrict']),
            self::p('enableMoveJsFromHeaderToFooter'),
            self::op('assets', 'addStyleSheet', ['identifier' => 'normal', 'source' => 'fileadmin/test.css']),
            self::op('assets', 'addJavaScript', ['identifier' => 'prio', 'source' => 'fileadmin/test.js', 'attributes' => [], 'options' => ['priority' => true]]),
            self::op('assets', 'addInlineJavaScript', ['identifier' => 'inline', 'source' => 'var i;']),
            self::p('addJsFile', ['file' => 'fileadmin/test2.js']),
        ]);
    }

    private function resourceCases(): \Generator
    {
        $identifiers = [
            self::EXT . 'Css/main.css',
            self::EXT . 'Css/missing.css',
            'EXT:rust_oracle_page_renderer/Resources/Assets/asset.css',
            'EXT:rust_oracle_page_renderer/Resources/Single/single.css',
            'EXT:rust_oracle_page_renderer/Resources/Single/other.css',
            'EXT:rust_oracle_page_renderer/Resources/Private/Templates/PageRenderer.html',
            'EXT:rust_oracle_page_renderer/Configuration/JavaScriptModules.php',
            'EXT:rust_oracle_page_renderer/composer.json',
            'EXT:rust_oracle_page_renderer/Resources/PublicX/a.css',
            'EXT:rust_oracle_page_renderer/Resources/Public',
            'EXT:rust_oracle_page_renderer/Resources/Public/',
            'EXT:rust_oracle_page_renderer/',
            'EXT:rust_oracle_page_renderer/../core/x.css',
            'EXT:rust_oracle_page_renderer/Resources/Public/Css/main.css?query=1#frag',
            'EXT:rust_oracle_page_renderer//double.css',
            'EXT:typo3tests/rust-oracle-page-renderer/Resources/Public/Css/main.css',
            'EXT:rust_oracle_page_renderer_two/Resources/Public/JavaScript/entry.js',
            'EXT:core/Resources/Public/foo.ext',
            'EXT:core/Resources/Public/Images/missing.svg',
            'EXT:test_system_resources/Resources/Public2/file.css',
            'EXT:test_system_resources/Resources/Public3/file.css',
            'EXT:test_system_resources/Resources/Public4/file.css',
            'EXT:test_system_resources/Resources/PublicFiles/Html/ToBePublished2.html.missing',
            'EXT:test_system_resources/Resources/PublicFiles/Html/ToBePublished1.html.missing',
            'EXT:unknown/Resources/Public/x.css',
            'EXT:',
            'EXT:core',
            'PKG:typo3tests/rust-oracle-page-renderer:Resources/Public/Css/main.css',
            'PKG:rust_oracle_page_renderer:Resources/Public/Css/main.css',
            'PKG:typo3/cms-core:Resources/Public/foo.ext',
            'PKG:typo3/app:typo3temp/assets/css/oracle.css',
            'PKG:typo3/app:fileadmin/test.css',
            'PKG:unknown/package:x.css',
            'PKG:core:/absolute.css',
            'PKG:core:',
            'PKG:core',
            'pkg:core:x',
            'typo3temp/assets/css/oracle.css',
            '/typo3temp/assets/css/oracle.css',
            'typo3temp/assets/css/oracle.css?v=1',
            'typo3temp/assets/css/missing.css',
            'typo3temp/assets/images/t.png',
            'typo3conf/ext/rust_oracle_page_renderer/Resources/Public/Css/main.css',
            'fileadmin/test.css',
            '/fileadmin/test.css',
            'fileadmin/sub dir/my file.css',
            'fileadmin/missing.css',
            'fileadmin/../typo3temp/assets/css/oracle.css',
            'fileadmin',
            'FAL:1:/test.css',
            'FAL:1:/missing.css',
            'FAL:2:/test.css',
            'FAL:a:/test.css',
            'FAL:1',
            '__PROJECT__/typo3temp/assets/css/oracle.css',
            '/etc/hosts',
            '/nonexistent/file.css',
            'https://example.com/a.css',
            'https://example.com:8443/a b.css?x=1&y=ä#frag',
            'HTTPS://Example.COM/x.css',
            'http://user:pass@example.com:80/x.css',
            '//cdn.example.com/x.css',
            'ftp://example.com/x.css',
            'URI:/relative/path.css',
            'URI:https://example.com/u.css',
            'URI:relative.css',
            'https://',
            'mailto:x@example.com',
            '',
        ];
        $requests = [
            'default' => self::request(),
            'sub' => self::request('/sub/'),
            'abs ref prefix' => self::request('/', ['absRefPrefix' => ' /prefix/ ']),
            'abs ref prefix auto' => self::request('/sub/', ['absRefPrefix' => 'auto']),
            'empty typoscript' => self::request('/sub/', []),
            'force absolute' => self::request('/sub/', ['forceAbsoluteUrls' => '1', 'absRefPrefix' => '/ignored/']),
            'no request' => null,
        ];
        $projectPath = Environment::getProjectPath();
        foreach ($identifiers as $identifier) {
            $identifier = str_replace('__PROJECT__', $projectPath, $identifier);
            foreach ($requests as $requestName => $request) {
                if ($requestName !== 'default' && !in_array($identifier, [self::EXT . 'Css/main.css', 'typo3temp/assets/css/oracle.css', 'fileadmin/sub dir/my file.css', 'https://example.com/a.css', 'URI:/relative/path.css', 'PKG:typo3/cms-core:Resources/Public/foo.ext'], true)) {
                    continue;
                }
                yield ['kind' => 'resource', 'name' => 'resource ' . $identifier . ' ' . $requestName, 'identifier' => $identifier, 'request' => $request, 'options' => null];
            }
        }
        $optionVariants = [
            'no cache busting' => ['cacheBusting' => false],
            'empty prefix' => ['uriPrefix' => ''],
            'custom prefix' => ['uriPrefix' => 'https://static.example.com/'],
            'absolute' => ['absoluteUri' => true],
            'absolute with custom prefix' => ['absoluteUri' => true, 'uriPrefix' => '/p/'],
        ];
        foreach ([self::EXT . 'Css/main.css', 'fileadmin/test.css', 'typo3temp/assets/css/oracle.css', 'EXT:core/Resources/Public/Icons/Extension.svg', 'EXT:test_system_resources/Resources/PublicFiles/Html/ToBePublished1.html', 'https://example.com/a.css', 'URI:/relative/path.css'] as $identifier) {
            foreach ($optionVariants as $optionName => $options) {
                if (in_array($identifier, ['EXT:core/Resources/Public/Icons/Extension.svg', 'EXT:test_system_resources/Resources/PublicFiles/Html/ToBePublished1.html'], true) && ($options['cacheBusting'] ?? true)) {
                    continue;
                }
                yield ['kind' => 'resource', 'name' => 'resource options ' . $identifier . ' ' . $optionName, 'identifier' => $identifier, 'request' => self::request('/sub/'), 'options' => $options];
            }
        }
        foreach ([self::EXT . 'Css/main.css', self::EXT . 'Css/missing.css', 'EXT:rust_oracle_page_renderer/Resources/Assets/asset.css', 'EXT:rust_oracle_page_renderer/Resources/Single/single.css', 'EXT:core/Resources/Public/foo.ext', 'EXT:test_system_resources/Resources/Public2/file.css', 'EXT:test_system_resources/Resources/Public4/file.css', 'EXT:test_system_resources/Resources/PublicFiles/Html/ToBePublished2.html.missing', 'PKG:typo3/cms-frontend:Resources/Public/x.js'] as $identifier) {
            foreach ([true, false] as $versionNumberInFilename) {
                yield ['kind' => 'resource', 'name' => 'resource composer ' . $identifier . ($versionNumberInFilename ? ' versioned' : ''), 'identifier' => $identifier, 'request' => self::request('/sub/'), 'options' => null, 'layout' => 'composer', 'versionNumberInFilename' => $versionNumberInFilename];
            }
        }
        foreach ([self::EXT . 'Css/main.css', 'typo3temp/assets/css/oracle.css', 'fileadmin/test.css', 'fileadmin/sub dir/my file.css', 'typo3temp/assets/css/oracle.css?v=1', 'https://example.com/a.css'] as $identifier) {
            yield ['kind' => 'resource', 'name' => 'resource versioned ' . $identifier, 'identifier' => $identifier, 'request' => self::request(), 'options' => null, 'versionNumberInFilename' => true];
            yield ['kind' => 'resource', 'name' => 'resource versioned without request ' . $identifier, 'identifier' => $identifier, 'request' => null, 'options' => null, 'versionNumberInFilename' => true];
        }
    }

    private function metaTagRegistryCases(): \Generator
    {
        $properties = ['description', 'og:title', 'og:image:width', 'og:nothing', 'twitter:card', 'x-ua-compatible', 'custom', 'DESCRIPTION', 'og:locale:alternate'];
        $upstream = (new \ReflectionMethod(\TYPO3\CMS\Core\Tests\Unit\MetaTag\MetaTagManagerRegistryTest::class, 'registerMetaTagManagersProvider'))->invoke(null);
        foreach ($upstream as $index => [$registrations]) {
            $list = [];
            foreach ($registrations as $registration) {
                $list[] = [$registration['name'], $registration['className'], $registration['before'], $registration['after']];
            }
            yield ['kind' => 'metaTagRegistry', 'name' => 'upstream registry ' . $index, 'registrations' => $list, 'properties' => $properties];
        }
        $extra = [
            'core default' => [['html5', Html5MetaTagManager::class, ['generic'], []], ['edge', EdgeMetaTagManager::class, ['generic'], []], ['opengraph', OpenGraphMetaTagManager::class, ['generic'], []], ['twitter', TwitterCardMetaTagManager::class, ['generic'], []]],
            'non existing class' => [['name', 'fake//class//name', [], []], ['html5', Html5MetaTagManager::class, [], []]],
            'same class twice' => [['first', Html5MetaTagManager::class, [], []], ['second', Html5MetaTagManager::class, [], []]],
            'after generic' => [['late', Html5MetaTagManager::class, [], ['generic']], ['og', OpenGraphMetaTagManager::class, [], []]],
            'numeric names' => [['10', Html5MetaTagManager::class, [], []], ['9', EdgeMetaTagManager::class, [], []], ['a', OpenGraphMetaTagManager::class, [], []]],
            'cycle' => [['a', Html5MetaTagManager::class, ['b'], []], ['b', EdgeMetaTagManager::class, ['a'], []]],
            'generic replaced' => [['generic', Html5MetaTagManager::class, [], []]],
            'before unknown' => [['x', OpenGraphMetaTagManager::class, ['unknown'], ['other']]],
        ];
        foreach ($extra as $name => $registrations) {
            yield ['kind' => 'metaTagRegistry', 'name' => 'registry ' . $name, 'registrations' => $registrations, 'properties' => $properties];
        }
    }

    private function orderingCases(): \Generator
    {
        $cases = [
            'empty' => [],
            'single' => ['a' => []],
            'alphabetical without dependencies' => ['c' => [], 'a' => [], 'b' => []],
            'before' => ['a' => ['before' => ['b']], 'b' => []],
            'after' => ['a' => ['after' => ['b']], 'b' => []],
            'chain' => ['a' => ['after' => ['b']], 'b' => ['after' => ['c']], 'c' => []],
            'missing referenced' => ['a' => ['before' => ['missing']], 'b' => ['after' => ['other']]],
            'numeric keys' => [10 => [], 9 => [], '1a' => [], 'b' => ['before' => [9]]],
            'mixed numeric strings' => ['10' => ['after' => ['9']], '9' => [], '1e1' => [], 'x' => []],
            'cycle' => ['a' => ['before' => ['b']], 'b' => ['before' => ['a']]],
            'self cycle' => ['a' => ['before' => ['a']]],
            'non array relations' => ['a' => ['before' => 'b'], 'b' => ['after' => null]],
            'diamond' => ['top' => ['before' => ['left', 'right']], 'left' => ['before' => ['bottom']], 'right' => ['before' => ['bottom']], 'bottom' => []],
            'meta tag managers' => ['generic' => [], 'html5' => ['before' => ['generic']], 'edge' => ['before' => ['generic']], 'opengraph' => ['before' => ['generic']], 'twitter' => ['before' => ['generic']]],
            'page title providers' => ['record' => [], 'recordTitle' => ['before' => ['record']], 'seo' => ['before' => ['record']]],
            'many roots' => ['z' => ['after' => ['y']], 'y' => [], 'x' => ['after' => ['y']], 'w' => [], 'v' => ['before' => ['w', 'z']]],
        ];
        foreach ($cases as $name => $items) {
            yield ['kind' => 'ordering', 'name' => 'ordering ' . $name, 'items' => $items];
        }
    }

    private function pageTitleCases(): \Generator
    {
        $core = [
            'record.' => ['provider' => 'TYPO3\\CMS\\Core\\PageTitle\\RecordPageTitleProvider'],
            'recordTitle.' => ['provider' => 'TYPO3\\CMS\\Core\\PageTitle\\RecordTitleProvider', 'before' => 'record'],
            'seo.' => ['provider' => 'TYPO3\\CMS\\Seo\\PageTitle\\SeoTitlePageTitleProvider', 'before' => 'record'],
        ];
        $page = ['uid' => 1, 'title' => 'Page title', 'seo_title' => 'SEO title'];
        $cases = [
            'core providers' => [$core, $page, ''],
            'core providers with record title' => [$core, $page, 'Plugin title'],
            'core providers without seo title' => [$core, ['title' => 'Page title', 'seo_title' => ''], ''],
            'core providers zero seo title' => [$core, ['title' => 'Page title', 'seo_title' => '0'], ''],
            'core providers numeric title' => [$core, ['title' => 42], ''],
            'no titles' => [$core, ['title' => ''], ''],
            'no providers' => [[], $page, 'x'],
            'seo after record' => [['record.' => $core['record.'], 'seo.' => ['provider' => 'TYPO3\\CMS\\Seo\\PageTitle\\SeoTitlePageTitleProvider', 'after' => 'record']], $page, ''],
            'unknown provider class' => [['unknown.' => ['provider' => 'Vendor\\Unknown'], 'record.' => $core['record.']], $page, ''],
            'not a provider' => [['x.' => ['provider' => \stdClass::class]] + $core, ['title' => 'T'], ''],
            'missing provider key' => [['x.' => ['before' => 'record']] + $core, ['title' => 'T'], ''],
            'comma separated order' => [['a.' => ['provider' => 'TYPO3\\CMS\\Core\\PageTitle\\RecordTitleProvider', 'before' => ' record , seo ,'], 'seo.' => ['provider' => 'TYPO3\\CMS\\Seo\\PageTitle\\SeoTitlePageTitleProvider', 'after' => 'record'], 'record.' => $core['record.']], $page, ''],
            'array order' => [['a.' => ['provider' => 'TYPO3\\CMS\\Seo\\PageTitle\\SeoTitlePageTitleProvider', 'before.' => ['10' => 'record']], 'record' => 'node value', 'record.' => $core['record.']], $page, ''],
            'node value with order' => [['a' => 'x', 'a.' => ['provider' => 'TYPO3\\CMS\\Seo\\PageTitle\\SeoTitlePageTitleProvider', 'after' => 'record', 'after.' => ['1' => 'b']]] + $core, $page, ''],
            'cycle' => [['a.' => ['provider' => 'TYPO3\\CMS\\Core\\PageTitle\\RecordPageTitleProvider', 'before' => 'b'], 'b.' => ['provider' => 'TYPO3\\CMS\\Core\\PageTitle\\RecordPageTitleProvider', 'before' => 'a']], $page, ''],
            'lowercase class' => [['record.' => ['provider' => 'typo3\\cms\\core\\pagetitle\\recordpagetitleprovider']], $page, ''],
        ];
        foreach ($cases as $name => [$providers, $pageRecord, $recordTitle]) {
            yield ['kind' => 'pageTitle', 'name' => 'title ' . $name, 'config' => ['pageTitleProviders.' => $providers], 'pageRecord' => $pageRecord, 'recordTitle' => $recordTitle];
        }
        yield ['kind' => 'pageTitle', 'name' => 'title from cache', 'config' => ['pageTitleProviders.' => $core], 'pageRecord' => ['title' => ''], 'recordTitle' => '', 'cache' => ['TYPO3\\CMS\\Core\\PageTitle\\RecordTitleProvider' => 'Cached plugin title']];
        yield ['kind' => 'pageTitle', 'name' => 'title cache ignored for found title', 'config' => ['pageTitleProviders.' => $core], 'pageRecord' => $page, 'recordTitle' => '', 'cache' => ['TYPO3\\CMS\\Core\\PageTitle\\RecordPageTitleProvider' => 'stale', 'other' => 'kept']];
        yield ['kind' => 'pageTitle', 'name' => 'title cache zero', 'config' => ['pageTitleProviders.' => $core], 'pageRecord' => ['title' => '0'], 'recordTitle' => '0', 'cache' => ['TYPO3\\CMS\\Core\\PageTitle\\RecordPageTitleProvider' => '0']];
        yield ['kind' => 'pageTitle', 'name' => 'title provider configuration scalar', 'config' => ['pageTitleProviders' => 'x', 'pageTitleProviders.' => ['scalar' => 'value'] + $core], 'pageRecord' => $page, 'recordTitle' => ''];
        yield ['kind' => 'pageTitle', 'name' => 'title order invalid', 'config' => ['pageTitleProviders.' => ['a.' => ['provider' => 'TYPO3\\CMS\\Core\\PageTitle\\RecordPageTitleProvider', 'before' => 5]]], 'pageRecord' => $page, 'recordTitle' => ''];
    }
}
