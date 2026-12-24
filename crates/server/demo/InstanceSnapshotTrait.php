<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Server;

use TYPO3\CMS\Backend\CodeEditor\CodeEditor;
use TYPO3\CMS\Backend\Configuration\SiteTcaConfiguration;
use TYPO3\CMS\Backend\Module\ModuleInterface;
use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\ImportMapFactory;
use TYPO3\CMS\Core\Utility\ArrayUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;

/**
 * Writes the instance of a functional test as snapshot for the Rust server: `instance.json`
 * (packages, TCA, TYPO3_CONF_VARS, paths, backend data) and `database.sqlite`.
 */
trait InstanceSnapshotTrait
{
    private function writeInstance(string $target): void
    {
        $json = json_encode($this->environment(), JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT);
        $json = str_replace([Environment::getProjectPath(), rtrim(ORIGINAL_ROOT, '/')], ['/instance', '/repository'], $json);
        file_put_contents($target . '/instance.json', $json . "\n");
        // What crates/server/tests/environment.rs compares
        if (preg_match('#/(demo|camino)-instance$#', $target, $match)) {
            $recorded = array_diff_key(json_decode($json, true), ['schema' => 1, 'importMaps' => 1]);
            file_put_contents(
                rtrim(ORIGINAL_ROOT, '/') . '/crates/server/tests/fixtures/' . $match[1] . '.json',
                json_encode($recorded, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION) . "\n"
            );
        }
        // The database lives in the tmpfs of the test instances; copy it out before it is gone.
        copy($GLOBALS['TYPO3_CONF_VARS']['DB']['Connections']['Default']['path'], $target . '/database.sqlite');
        self::assertFileExists($target . '/database.sqlite');
    }

    /**
     * The merged `Configuration/Backend/Modules.php` of the active packages, as the
     * `backend.modules` service collects them.
     */
    private function moduleConfigurations(): array
    {
        $modules = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $file = $package->getPackagePath() . 'Configuration/Backend/Modules.php';
            if (!is_file($file)) {
                continue;
            }
            $definitions = require $file;
            if (!is_array($definitions)) {
                continue;
            }
            foreach ($definitions as &$definition) {
                $definition['packageName'] = $package->getValueFromComposerManifest('name');
                $definition['absolutePackagePath'] = $package->getPackagePath();
            }
            unset($definition);
            $modules = array_merge($modules, $definitions);
        }
        return json_decode(json_encode($modules, JSON_PARTIAL_OUTPUT_ON_ERROR), true);
    }

    /**
     * The merged "Configuration/Extbase/Persistence/Classes.php" of all packages.
     */
    private function persistenceClasses(): array
    {
        $classes = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $file = $package->getPackagePath() . 'Configuration/Extbase/Persistence/Classes.php';
            if (is_file($file)) {
                ArrayUtility::mergeRecursiveWithOverrule($classes, require $file, true, false);
            }
        }
        return $classes;
    }

    /**
     * Packages of the testing framework that are no part of a real instance.
     */
    private function omittedPackages(): array
    {
        return ['json_response', 'private_container'];
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            if (in_array($package->getPackageKey(), $this->omittedPackages(), true)) {
                continue;
            }
            $javaScriptModules = $package->getPackagePath() . 'Configuration/JavaScriptModules.php';
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'version' => $package->getPackageMetaData()->getVersion(),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
                'javaScriptModules' => is_file($javaScriptModules) ? require $javaScriptModules : null,
            ];
        }
        $routes = [];
        foreach ($this->get(Router::class)->getRoutes() as $identifier => $route) {
            $options = $route->getOptions();
            unset($options['compiler_class'], $options['utf8'], $options['absolutePackagePath']);
            if (($options['module'] ?? null) instanceof ModuleInterface) {
                $options['module'] = $options['module']->getIdentifier();
            }
            $routes[$identifier] = [
                'path' => $route->getPath(),
                'methods' => $route->getMethods(),
                'options' => json_decode(json_encode($options, JSON_PARTIAL_OUTPUT_ON_ERROR), true),
            ];
        }
        $importMap = $this->get(ImportMapFactory::class)->create();
        $importMaps = array_diff_key(
            (new \ReflectionMethod($importMap, 'getImportMaps'))->invoke($importMap),
            array_flip($this->omittedPackages())
        );
        $resolver = $this->get(MiddlewareStackResolver::class);
        $schema = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME)
            ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%'")
            ->fetchFirstColumn();
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'labelsPath' => Environment::getLabelsPath(),
            'context' => 'Production',
            'packages' => $packages,
            'schema' => $schema,
            'middlewares' => [
                'core' => array_keys($resolver->resolve('core')->getArrayCopy()),
                'backend' => array_keys($resolver->resolve('backend')->getArrayCopy()),
            ],
            'routes' => $routes,
            'modules' => $this->moduleConfigurations(),
            'backendIconsCacheIdentifier' => $this->get(IconRegistry::class)->getBackendIconsCacheIdentifier(),
            'javaScriptLanguageDomainCacheIdentifier' => $this->get(PackageDependentCacheIdentifier::class)
                ->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString(),
            'importMaps' => $importMaps,
            'tca' => $GLOBALS['TCA'],
            'siteTca' => $this->get(SiteTcaConfiguration::class)->getTca(),
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'BE' => $GLOBALS['TYPO3_CONF_VARS']['BE'],
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
                'SYS' => ['displayErrors' => 0, 'debugExceptionHandler' => ''] + $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'MAIL' => $GLOBALS['TYPO3_CONF_VARS']['MAIL'],
                'EXTENSIONS' => $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'] ?? [],
                'EXTCONF' => [
                    'backend' => $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['backend'] ?? [],
                    'extbase' => $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'] ?? [],
                ],
                'LANG' => $GLOBALS['TYPO3_CONF_VARS']['LANG'] ?? [],
                'RTE' => $GLOBALS['TYPO3_CONF_VARS']['RTE'] ?? [],
            ],
            'codeEditor' => json_decode(json_encode((new \ReflectionMethod(CodeEditor::class, 'buildConfiguration'))->invoke(GeneralUtility::makeInstance(CodeEditor::class))), true),
            'persistenceClasses' => $this->persistenceClasses(),
            'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize(),
        ];
    }
}
