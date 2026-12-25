<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Configuration;

use Composer\InstalledVersions;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Backend\CodeEditor\CodeEditor;
use TYPO3\CMS\Backend\Configuration\SiteTcaConfiguration;
use TYPO3\CMS\Backend\Module\ModuleInterface;
use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Configuration\ConfigurationManager;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Crypto\HashService;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Localization\Locales;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Package\Cache\PackageStatesPackageCache;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\ImportMap;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\ModelService;
use TYPO3\CMS\Core\Service\DependencyOrderingService;
use TYPO3\CMS\Core\Utility\ArrayUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records what an instance consists of besides TCA and `ext_localconf.php`: for each system
 * extension with its requirements, for all of them, for the extensions of the demo instances and
 * for extensions that change the configuration of others.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/InstanceOracleTest.php
 *
 * `values` holds each distinct value once, the instances refer to them by index.
 */
final class InstanceOracleTest extends FunctionalTestCase
{
    /** Packages of the testing framework */
    private const OMITTED = ['json_response', 'private_container'];

    /** The testing framework always loads these */
    private const DEFAULT_EXTENSIONS = ['core', 'backend', 'frontend', 'extbase', 'fluid'];

    private static string $dataSet = '';
    private static array $instances = [];
    private static array $values = [];

    public static function instances(): iterable
    {
        $all = array_map(basename(...), glob(self::root() . '/typo3/sysext/*', GLOB_ONLYDIR));
        sort($all);
        foreach ($all as $extension) {
            yield $extension => [self::requirements($extension), []];
        }
        yield 'all' => [array_values(array_diff($all, self::DEFAULT_EXTENSIONS)), []];
        yield 'demo' => [
            ['fluid_styled_content', 'felogin', 'rte_ckeditor', 'filelist', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'],
            ['crates/server/demo/Extensions/rust_demo'],
        ];
        yield 'camino' => [
            ['impexp', 'theme_camino', 'rte_ckeditor', 'filelist', 'filemetadata', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'],
            [],
        ];
        // Files that change those of other packages and use what no system extension does
        yield 'changes' => [['rte_ckeditor'], ['crates/configuration/oracle/Extensions/test_configuration']];
        yield 'site overrides' => [[], [
            'typo3/sysext/backend/Tests/Functional/Fixtures/Extensions/test_configoverride_first',
            'typo3/sysext/backend/Tests/Functional/Fixtures/Extensions/test_configoverride_second',
        ]];
    }

    /** The extension and the system extensions it requires, without those every instance has. */
    private static function requirements(string $extension): array
    {
        $result = [$extension];
        for ($i = 0; $i < count($result); $i++) {
            $composer = json_decode(file_get_contents(self::root() . '/typo3/sysext/' . $result[$i] . '/composer.json'), true);
            foreach (array_keys($composer['require']) as $name) {
                $key = str_replace(['typo3/cms-', '-'], ['', '_'], $name);
                if (str_starts_with($name, 'typo3/cms-') && is_dir(self::root() . '/typo3/sysext/' . $key) && !in_array($key, $result, true)) {
                    $result[] = $key;
                }
            }
        }
        return array_values(array_diff($result, self::DEFAULT_EXTENSIONS));
    }

    private static function root(): string
    {
        return rtrim(ORIGINAL_ROOT, '/');
    }

    /** The container class is named after the path, the time and the size of the package states. */
    protected static function getInstanceIdentifier(): string
    {
        return substr(sha1(self::class . self::$dataSet), 0, 7);
    }

    protected function setUp(): void
    {
        [$this->coreExtensionsToLoad, $this->testExtensionsToLoad] = $this->providedData() ?: [[], []];
        self::$dataSet = (string)$this->dataName();
        // Each data set gets an instance of its own
        (new \ReflectionProperty(FunctionalTestCase::class, 'currentTestCaseClass'))->setValue(null, '');
        parent::setUp();
    }

    #[Test]
    #[DataProvider('instances')]
    public function record(array $extensions, array $testExtensions): void
    {
        $packages = [];
        foreach ($this->activePackages() as $key => $package) {
            $packages[$key] = [
                'composerName' => $package->getValueFromComposerManifest('name'),
                'version' => $package->getPackageMetaData()->getVersion(),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
            ];
        }
        foreach ($extensions as $extension) {
            // The backend replaces "setup"
            self::assertArrayHasKey($extension === 'setup' ? 'backend' : $extension, $packages);
        }
        [$bust, $identifiers] = $this->identifiers();
        self::$instances[$this->dataName()] = [
            'packages' => $this->references($packages),
            'packageManagerOrder' => $this->packageManagerOrder(),
            'labelsPath' => $this->normalize(Environment::getLabelsPath()),
            'middlewares' => array_map($this->references(...), $this->middlewares()),
            'routes' => $this->references($this->routes()),
            'modules' => $this->references($this->modules()),
            'importMapBust' => $bust,
            'importMaps' => $this->references($this->importMaps($bust)),
            'identifiers' => $identifiers,
            'siteTca' => $this->references($this->siteTca()),
            'codeEditor' => array_map($this->references(...), $this->plain((new \ReflectionMethod(CodeEditor::class, 'buildConfiguration'))->invoke(new CodeEditor()))),
            'persistenceClasses' => $this->references($this->persistenceClasses()),
            'contentSecurityPolicies' => $this->references($this->contentSecurityPolicies()),
        ];
    }

    #[Test]
    public function write(): void
    {
        self::assertCount(count(iterator_to_array(self::instances())), self::$instances);
        $configurations = [];
        foreach ($this->settings() as $name => $settings) {
            $configurationManager = new class ($settings) extends ConfigurationManager {
                public function __construct(private readonly array $settings) {}

                public function getLocalConfiguration(): array
                {
                    return $this->settings;
                }
            };
            $configurations[] = ['name' => $name, 'settings' => $settings, 'configuration' => $configurationManager->getMergedLocalConfiguration()];
        }
        $installed = array_values(array_filter(
            InstalledVersions::getInstalledPackages(),
            static fn(string $name): bool => InstalledVersions::isInstalled($name, false),
        ));
        sort($installed);
        $this->writeFixture('system.json', [
            'configurations' => $configurations,
            'composerPackages' => $installed,
            'locales' => $this->locales(),
        ]);
        $this->writeFixture('instances.json', [
            'instances' => self::$instances,
            'values' => array_map(static fn(string $json): mixed => json_decode($json), array_keys(self::$values)),
        ]);
    }

    private function settings(): iterable
    {
        yield 'none' => [];
        $settings = $this->get(ConfigurationManager::class)->getLocalConfiguration();
        // Has a path of the test instance
        unset($settings['DB']);
        yield 'instance' => $settings;
        yield 'changes' => [
            'BE' => ['lockIP' => 5, 'debug' => '__UNSET', 'newKey' => ['a' => 1, 'b' => null], 'passwordHashing' => 'no array', 'HTTP' => []],
            'EXTENSIONS' => ['backend' => ['loginLogo' => '']],
            'GFX' => ['processor_stripColorProfileParameters' => ['+x'], 'jpg_quality' => 0],
            'NEW' => [],
        ];
        yield 'unset parameters' => ['GFX' => ['processor_stripColorProfileParameters' => null]];
        yield 'empty parameters' => ['GFX' => ['processor_stripColorProfileParameters' => []]];
    }

    private function writeFixture(string $file, array $data): void
    {
        file_put_contents(
            self::root() . '/crates/configuration/tests/fixtures/' . $file,
            json_encode($data, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR) . "\n"
        );
    }

    /** Replaces each value by its index in the list of distinct values. */
    private function references(array $values): array
    {
        $references = [];
        foreach ($values as $key => $value) {
            $json = $this->normalize(json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR));
            self::$values[$json] ??= count(self::$values);
            $references[] = [$key, self::$values[$json]];
        }
        return $references;
    }

    private function normalize(string $text): string
    {
        return str_replace([Environment::getProjectPath(), self::root()], ['/instance', '/repository'], $text);
    }

    /** Objects such as JavaScriptModuleInstruction as the arrays they are in JSON. */
    private function plain(array $value): array
    {
        return json_decode(json_encode($value, JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR), true);
    }

    private function activePackages(): array
    {
        return array_diff_key($this->get(PackageManager::class)->getActivePackages(), array_flip(self::OMITTED));
    }

    /** The order of the PackageManager. The instance has that of the testing framework. */
    private function packageManagerOrder(): array
    {
        $packageManager = clone $this->get(PackageManager::class);
        (new \ReflectionMethod($packageManager, 'sortActivePackagesByDependencies'))->invoke($packageManager);
        return array_values(array_diff(array_keys($packageManager->getActivePackages()), self::OMITTED));
    }

    private function middlewares(): array
    {
        $resolver = $this->get(MiddlewareStackResolver::class);
        $stacks = (new \ReflectionMethod($resolver, 'loadConfiguration'))->invoke($resolver)->getArrayCopy();
        foreach ($stacks as $stack => $middlewares) {
            // Without those of the testing framework
            $stacks[$stack] = array_filter($middlewares, static fn(string $name): bool => !str_starts_with($name, 'typo3/json-response/'), ARRAY_FILTER_USE_KEY);
        }
        return (new \ReflectionMethod($resolver, 'sanitizeMiddlewares'))->invoke($resolver, new \ArrayObject($stacks));
    }

    private function routes(): array
    {
        $routes = [];
        $aliases = [];
        foreach ($this->get(Router::class)->getRouteCollection()->getAliases() as $alias => $target) {
            $aliases[$target->getId()][] = $alias;
        }
        foreach ($this->get(Router::class)->getRoutes() as $identifier => $route) {
            $options = $route->getOptions();
            unset($options['compiler_class'], $options['utf8'], $options['absolutePackagePath']);
            if (($options['module'] ?? null) instanceof ModuleInterface) {
                $options['module'] = $options['module']->getIdentifier();
            }
            $routes[$identifier] = ['path' => $route->getPath(), 'methods' => $route->getMethods(), 'defaults' => $route->getDefaults(), 'options' => $this->plain($options)];
            if ($route->getRequirements() !== []) {
                $routes[$identifier]['requirements'] = $route->getRequirements();
            }
            // The Rust router asks the module registry for those of modules
            if (isset($aliases[$identifier]) && !isset($options['module'])) {
                $routes[$identifier]['aliases'] = $aliases[$identifier];
            }
        }
        return $routes;
    }

    private function modules(): array
    {
        $modules = $this->get('backend.modules')->getArrayCopy();
        foreach ($modules as $identifier => $module) {
            // Packages with a service provider have "Classes/../" in the path
            $package = $this->get(PackageManager::class)->getPackage($module['packageName']);
            $modules[$identifier]['absolutePackagePath'] = $package->getPackagePath();
        }
        return $this->plain($modules);
    }

    private function importMap(): ImportMap
    {
        return new ImportMap($this->get(HashService::class), array_values($this->activePackages()));
    }

    /**
     * The files of a folder come in the order of `readdir()`, which depends on the file system.
     * They are recorded in the order of their names, everything else is as in the original.
     */
    private function importMaps(string $bust): array
    {
        $importMap = $this->importMap();
        $importMaps = $this->withProjectPath(static fn(): array => (new \ReflectionMethod($importMap, 'computeImportMaps'))->invoke($importMap));
        foreach ($importMaps as $package => &$configuration) {
            $file = $this->get(PackageManager::class)->getPackage($package)->getPackagePath() . 'Configuration/JavaScriptModules.php';
            $configured = array_intersect_key($configuration['imports'], (require $file)['imports'] ?? []);
            $files = array_diff_key($configuration['imports'], $configured);
            self::assertSame($configuration['imports'], $configured + $files);
            $folders = array_filter(array_keys($configured), static fn(string $specifier): bool => str_ends_with($specifier, '/'));
            $folder = static fn(string $name): int => array_key_first(array_filter($folders, static fn(string $prefix): bool => str_starts_with($name, $prefix)));
            uksort($files, static fn(string $a, string $b): int => [$folder($a), str_replace('/', "\0", $a)] <=> [$folder($b), str_replace('/', "\0", $b)]);
            $configuration['imports'] = $configured + $files;
        }
        return json_decode(str_replace($bust, '{bust}', json_encode($importMaps)), true);
    }

    /** Hashes contain the project path, which has to be the same on every machine. */
    private function withProjectPath(\Closure $function): mixed
    {
        $arguments = [
            Environment::getContext(), Environment::isCli(), Environment::isComposerMode(), Environment::getProjectPath(), Environment::getPublicPath(),
            Environment::getVarPath(), Environment::getConfigPath(), Environment::getCurrentScript(), Environment::isWindows() ? 'WINDOWS' : 'UNIX',
        ];
        Environment::initialize(...array_replace($arguments, [3 => '/instance']));
        try {
            return $function();
        } finally {
            Environment::initialize(...$arguments);
        }
    }

    private function identifiers(): array
    {
        // The identifier of the package states has the path, the time and the size of the file
        $file = '/tmp/PackageStates.php';
        file_put_contents($file, str_repeat('x', 1000 + count($this->activePackages())));
        touch($file, 1733400000);
        clearstatcache();
        $packageManager = new PackageManager(new DependencyOrderingService(), $file, '/instance');
        $packageManager->setPackageCache(new PackageStatesPackageCache($file, $this->get(CacheManager::class)->getCache('core')));
        $importMap = $this->importMap();
        return $this->withProjectPath(static function () use ($packageManager, $importMap, $file): array {
            preg_match('/\?bust=(\w+)/', json_encode((new \ReflectionMethod($importMap, 'computeImportMaps'))->invoke($importMap)), $match);
            $identifier = new PackageDependentCacheIdentifier($packageManager);
            return [$match[1], [
                'file' => $file,
                'time' => filemtime($file),
                'size' => filesize($file),
                'packages' => $packageManager->getCacheIdentifier(),
                'backendIcons' => $identifier->withPrefix('BackendIcons')->toString(),
                'javaScriptLanguageDomain' => $identifier->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString(),
            ]];
        });
    }

    /** The tables come in the order of `readdir()`, too, and are recorded in that of their names. */
    private function siteTca(): array
    {
        $tca = $this->get(SiteTcaConfiguration::class)->getTca();
        ksort($tca);
        return $tca;
    }

    private function persistenceClasses(): array
    {
        $classes = [];
        foreach ($this->activePackages() as $package) {
            $file = $package->getPackagePath() . 'Configuration/Extbase/Persistence/Classes.php';
            if (is_file($file)) {
                ArrayUtility::mergeRecursiveWithOverrule($classes, require $file, true, false);
            }
        }
        return $classes;
    }

    /** The mutations of each package by scope, sources as in the `csp.yaml` of a site. */
    private function contentSecurityPolicies(): array
    {
        $result = [];
        $model = $this->get(ModelService::class);
        foreach ($this->activePackages() as $key => $package) {
            $file = $package->getPackagePath() . 'Configuration/ContentSecurityPolicies.php';
            foreach (is_file($file) ? require $file : [] as $scope => $collection) {
                foreach ($collection->mutations as $mutation) {
                    $result[$key][(string)$scope]['mutations'][] = [
                        'mode' => $mutation->mode->value,
                        'directive' => $mutation->directive->value,
                        'sources' => $model->serializeSources(...$mutation->sources),
                    ];
                }
            }
        }
        return $result;
    }

    /** `getAllSystemLocales()` for outputs of `locale -a`, which it runs from the PATH. */
    private function locales(): array
    {
        $directory = '/tmp/locale-command';
        @mkdir($directory);
        $path = getenv('PATH');
        $result = [['output' => null, 'locales' => Locales::getAllSystemLocales()]];
        foreach ([
            "C\nC.utf8\nPOSIX\nde_DE.utf8\nde_DE\nen_US.utf8\nen_US.iso88591\n",
            "en_US.UTF-8\nEN_us\nde_DE@euro\nde_DE.ISO8859-15@euro\nzh_Hans_CN.UTF-8\nsr_RS@latin\nsr_RS\nno_NO.ISO8859-1\nno_NO.ISO8859-15\n",
            "a10\na9\nB1\n\nc\nposix.UTF-8\nca_ES.UTF-8@valencia\nit_CH \n",
            '',
        ] as $output) {
            file_put_contents($directory . '/output', $output);
            file_put_contents($directory . '/locale', "#!/bin/sh\ncat $directory/output\n");
            chmod($directory . '/locale', 0755);
            putenv('PATH=' . $directory . ':' . $path);
            $result[] = ['output' => $output, 'locales' => Locales::getAllSystemLocales()];
            putenv('PATH=' . $path);
        }
        return $result;
    }
}
