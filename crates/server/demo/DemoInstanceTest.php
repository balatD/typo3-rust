<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Server;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Backend\CodeEditor\CodeEditor;
use TYPO3\CMS\Backend\Module\ModuleInterface;
use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\ImportMapFactory;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Sets up a small demo instance and writes it as snapshot to `var/demo-instance/` for the
 * Rust server: `instance.json` (packages, TCA, TYPO3_CONF_VARS, paths, backend data),
 * `database.sqlite` and the site configuration below `typo3conf/sites/`.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/server/demo/DemoInstanceTest.php
 *
 * Content: pages in English with German translations, content elements of several types
 * (hidden and scheduled ones, translated ones), a backend layout record used by "Products" and
 * its subpages, categories and the backend layout in the "Storage" folder.
 *
 * Backend users: "admin" (administrator) and "editor" (group "Editors": page and list module,
 * the page tree from "Home", English and German, the content types text, text & media, header
 * and bullet list), both with the password "password".
 */
final class DemoInstanceTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'rte_ckeditor', 'filelist', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'TYPO3 Rust Demo',
        ],
    ];

    /**
     * Packages of the testing framework that are no part of a real instance.
     */
    private const TESTING_PACKAGES = ['json_response', 'private_container'];

    private const TYPOSCRIPT = <<<'TYPOSCRIPT'
page = PAGE
page.10 = COA
page.10.10 = TEXT
page.10.10.field = title
page.10.10.htmlSpecialChars = 1
page.10.10.wrap = <h1>|</h1>
page.10.20 = TEXT
page.10.20.value = Rendered by the Rust port of TYPO3.
page.10.20.wrap = <p>|</p>
TYPOSCRIPT;

    #[Test]
    public function writeSnapshot(): void
    {
        $this->importCSVDataSet(__DIR__ . '/Fixtures/pages.csv');
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword('password');
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $connection->update('be_users', ['password' => $hash], ['deleted' => 0]);
        $this->writeSiteConfiguration(
            'demo',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            ],
        );
        $this->setUpFrontendRootPage(1, [], ['title' => 'Demo']);
        // A storage of its own: StorageRepository would otherwise create one and probe the case
        // sensitivity of the file system
        $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_storage')->insert('sys_file_storage', [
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
        ]);
        $this->get(ConnectionPool::class)->getConnectionForTable('sys_template')
            ->update('sys_template', ['config' => self::TYPOSCRIPT], ['pid' => 1]);
        // The editors work in "user_upload/" of fileadmin
        $this->get(ConnectionPool::class)->getConnectionForTable('sys_filemounts')->insert('sys_filemounts', [
            'uid' => 1,
            'pid' => 0,
            'title' => 'User uploads',
            'identifier' => '1:/user_upload/',
        ]);
        $this->get(ConnectionPool::class)->getConnectionForTable('be_groups')->update('be_groups', [
            'file_mountpoints' => '1',
            'file_permissions' => 'readFolder,writeFolder,addFolder,renameFolder,moveFolder,copyFolder,deleteFolder,'
                . 'readFile,writeFile,addFile,renameFile,replaceFile,moveFile,copyFile,deleteFile',
        ], ['uid' => 1]);

        $target = rtrim(ORIGINAL_ROOT, '/') . '/var/demo-instance';
        GeneralUtility::rmdir($target, true);
        GeneralUtility::mkdir_deep($target . '/typo3conf/sites/demo');
        GeneralUtility::mkdir_deep($target . '/typo3temp');
        GeneralUtility::mkdir_deep($target . '/fileadmin/user_upload/drafts');
        GeneralUtility::mkdir_deep($target . '/fileadmin/documents');
        file_put_contents($target . '/fileadmin/user_upload/notes.txt', "Notes of the editors\n");
        file_put_contents($target . '/fileadmin/user_upload/drafts/draft.txt', "A draft\n");
        file_put_contents($target . '/fileadmin/documents/report.csv', "month,visits\n1,42\n2,47\n");
        copy($this->instancePath . '/typo3conf/sites/demo/config.yaml', $target . '/typo3conf/sites/demo/config.yaml');
        $json = json_encode($this->environment(), JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT);
        $json = str_replace([Environment::getProjectPath(), rtrim(ORIGINAL_ROOT, '/')], ['/instance', '/repository'], $json);
        file_put_contents($target . '/instance.json', $json . "\n");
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

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            if (in_array($package->getPackageKey(), self::TESTING_PACKAGES, true)) {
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
            array_flip(self::TESTING_PACKAGES)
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
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'BE' => $GLOBALS['TYPO3_CONF_VARS']['BE'],
                'SYS' => ['displayErrors' => 0, 'debugExceptionHandler' => ''] + $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'EXTENSIONS' => $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'] ?? [],
                'EXTCONF' => ['backend' => $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['backend'] ?? []],
                'LANG' => $GLOBALS['TYPO3_CONF_VARS']['LANG'] ?? [],
                'RTE' => $GLOBALS['TYPO3_CONF_VARS']['RTE'] ?? [],
            ],
            'codeEditor' => json_decode(json_encode((new \ReflectionMethod(CodeEditor::class, 'buildConfiguration'))->invoke(GeneralUtility::makeInstance(CodeEditor::class))), true),
            'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize(),
        ];
    }
}
