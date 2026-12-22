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
use TYPO3\CMS\Core\Resource\ResourceFactory;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\ArrayUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

// The autoloader of the repository does not know the classes of the sitepackage.
require_once __DIR__ . '/Extensions/rust_demo/Classes/LoginForm.php';

/**
 * Sets up a small demo instance and writes it as snapshot to `var/demo-instance/` for the
 * Rust server: `instance.json` (packages, TCA, TYPO3_CONF_VARS, paths, backend data),
 * `database.sqlite` and the site configuration below `typo3conf/sites/`.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/server/demo/DemoInstanceTest.php
 *
 * Content: pages in English with German translations, content elements of several types
 * (hidden and scheduled ones, translated ones), a backend layout record used by "Products" and
 * its subpages, categories and the backend layout in the "Storage" folder, the page "Gallery"
 * with images and downloads of `fileadmin/` (indexed, with German metadata). The frontend uses
 * the site set of the sitepackage `rust_demo`: fluid_styled_content and a PAGEVIEW template.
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

    /**
     * The sitepackage: the site set `rust-demo/site` with a PAGEVIEW template, menus and the
     * content columns of the backend layouts.
     */
    protected array $testExtensionsToLoad = ['crates/server/demo/Extensions/rust_demo'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'TYPO3 Rust Demo',
        ],
    ];

    /**
     * Packages of the testing framework that are no part of a real instance.
     */
    private const TESTING_PACKAGES = ['json_response', 'private_container'];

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
            [],
            ['rust-demo/site'],
        );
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
        $this->provideGallery();
        $this->provideLogin();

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
        foreach (array_keys(self::GALLERY_FILES) as $file) {
            GeneralUtility::mkdir_deep(dirname($target . '/fileadmin/' . $file));
            copy($this->instancePath . '/fileadmin/' . $file, $target . '/fileadmin/' . $file);
            touch($target . '/fileadmin/' . $file, filemtime($this->instancePath . '/fileadmin/' . $file));
        }
        $json = json_encode($this->environment(), JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT);
        $json = str_replace([Environment::getProjectPath(), rtrim(ORIGINAL_ROOT, '/')], ['/instance', '/repository'], $json);
        file_put_contents($target . '/instance.json', $json . "\n");
        // The database lives in the tmpfs of the test instances; copy it out before it is gone.
        copy($GLOBALS['TYPO3_CONF_VARS']['DB']['Connections']['Default']['path'], $target . '/database.sqlite');
        self::assertFileExists($target . '/database.sqlite');
    }

    /** The files of the page "Gallery" below `fileadmin/`: repository fixtures or contents. */
    private const GALLERY_FILES = [
        'images/team.jpg' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/team-t3board10.jpg',
        'images/portrait.jpg' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/kasper-skarhoj1.jpg',
        'images/logo.png' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/typo3-logo.png',
        'downloads/brochure.pdf' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.pdf',
        'downloads/readme.txt' => "The files of the demo gallery.\n",
    ];

    /**
     * The page "Gallery" (German "Galerie") with text and media, an image grid that enlarges on
     * click and a list of downloads: the files of `fileadmin/images/` and `fileadmin/downloads/`,
     * indexed with titles, descriptions and German metadata, and their references.
     */
    private function provideGallery(): void
    {
        $root = rtrim(ORIGINAL_ROOT, '/');
        $uids = [];
        foreach (self::GALLERY_FILES as $file => $source) {
            $path = $this->instancePath . '/fileadmin/' . $file;
            GeneralUtility::mkdir_deep(dirname($path));
            if (str_ends_with($source, "\n")) {
                file_put_contents($path, $source);
            } else {
                copy($root . '/' . $source, $path);
            }
            touch($path, 1733400000);
            $uids[$file] = $this->get(ResourceFactory::class)->retrieveFileOrFolderObject('fileadmin/' . $file)->getUid();
        }
        $pool = $this->get(ConnectionPool::class);
        $metadata = [
            'images/team.jpg' => ['title' => 'The team', 'description' => 'The team at work', 'alternative' => 'Team photo'],
            'images/portrait.jpg' => ['title' => 'Portrait', 'alternative' => 'A portrait'],
            'images/logo.png' => ['title' => 'TYPO3 logo', 'alternative' => 'TYPO3 logo'],
            'downloads/brochure.pdf' => ['title' => 'Brochure', 'description' => 'All about the port'],
            'downloads/readme.txt' => ['description' => 'What the gallery shows'],
        ];
        $connection = $pool->getConnectionForTable('sys_file_metadata');
        foreach ($metadata as $file => $fields) {
            $connection->update('sys_file_metadata', $fields, ['file' => $uids[$file], 'sys_language_uid' => 0]);
        }
        foreach (['images/team.jpg' => ['title' => 'Das Team', 'description' => 'Das Team bei der Arbeit', 'alternative' => 'Teamfoto'], 'downloads/brochure.pdf' => ['title' => 'Broschüre', 'description' => 'Alles über die Portierung']] as $file => $fields) {
            $row = $connection->select(['*'], 'sys_file_metadata', ['file' => $uids[$file], 'sys_language_uid' => 0])->fetchAssociative();
            $parent = $row['uid'];
            unset($row['uid']);
            $connection->insert('sys_file_metadata', array_replace($row, $fields, ['sys_language_uid' => 1, 'l10n_parent' => $parent]));
        }
        $pages = $pool->getConnectionForTable('pages');
        $page = $pages->select(['*'], 'pages', ['uid' => 2])->fetchAssociative();
        $pages->insert('pages', array_replace($page, ['uid' => 20, 'sorting' => 640, 'title' => 'Gallery', 'slug' => '/gallery']));
        $translation = $pages->select(['*'], 'pages', ['uid' => 11])->fetchAssociative();
        $pages->insert('pages', array_replace($translation, ['uid' => 21, 'sorting' => 640, 'title' => 'Galerie', 'slug' => '/galerie', 'l10n_parent' => 20, 'l10n_source' => 20]));
        $content = $pool->getConnectionForTable('tt_content');
        $element = static fn(array $fields): array => $fields + [
            'pid' => 20, 'colPos' => 0, 'sys_language_uid' => 0, 'l18n_parent' => 0, 'l10n_source' => 0,
            'frame_class' => 'default', 'tstamp' => 1733400000, 'crdate' => 1733400000,
        ];
        $content->insert('tt_content', $element(['uid' => 40, 'sorting' => 256, 'CType' => 'textmedia', 'header' => 'Our team', 'bodytext' => '<p>The port renders images like upstream: galleries, crops, captions and links.</p>', 'imageorient' => 25, 'imagecols' => 1, 'assets' => 1]));
        $content->insert('tt_content', $element(['uid' => 41, 'sorting' => 512, 'CType' => 'image', 'header' => 'Impressions', 'imageorient' => 0, 'imagecols' => 3, 'image_zoom' => 1, 'image' => 3]));
        $content->insert('tt_content', $element(['uid' => 42, 'sorting' => 768, 'CType' => 'uploads', 'header' => 'Downloads', 'uploads_type' => 1, 'uploads_description' => 1, 'filelink_size' => 1, 'media' => 3]));
        $content->insert('tt_content', $element(['uid' => 43, 'sorting' => 256, 'CType' => 'textmedia', 'header' => 'Unser Team', 'bodytext' => '<p>Die Portierung rendert Bilder wie das Original.</p>', 'imageorient' => 25, 'imagecols' => 1, 'assets' => 1, 'sys_language_uid' => 1, 'l18n_parent' => 40, 'l10n_source' => 40]));
        $content->insert('tt_content', $element(['uid' => 44, 'sorting' => 768, 'CType' => 'uploads', 'header' => 'Dateien', 'uploads_type' => 1, 'uploads_description' => 1, 'filelink_size' => 1, 'media' => 3, 'sys_language_uid' => 1, 'l18n_parent' => 42, 'l10n_source' => 42]));
        $references = $pool->getConnectionForTable('sys_file_reference');
        $uid = 100;
        $reference = static function (string $file, int $element, string $field, int $sorting, array $fields = []) use ($references, $uids, &$uid): void {
            $references->insert('sys_file_reference', $fields + [
                'uid' => ++$uid, 'pid' => 20, 'uid_local' => $uids[$file], 'uid_foreign' => $element, 'tablenames' => 'tt_content',
                'fieldname' => $field, 'sorting_foreign' => $sorting, 'sys_language_uid' => 0, 'l10n_parent' => 0,
            ]);
        };
        $reference('images/team.jpg', 40, 'assets', 1);
        $reference('images/team.jpg', 41, 'image', 1);
        $reference('images/portrait.jpg', 41, 'image', 2, ['description' => 'Kasper Skårhøj']);
        $reference('images/logo.png', 41, 'image', 3, ['link' => 't3://page?uid=1']);
        $reference('downloads/brochure.pdf', 42, 'media', 1);
        $reference('downloads/readme.txt', 42, 'media', 2);
        $reference('images/team.jpg', 42, 'media', 3, ['title' => 'Team photo (JPEG)']);
        $reference('images/team.jpg', 43, 'assets', 1, ['sys_language_uid' => 1, 'l10n_parent' => 101]);
        $reference('downloads/brochure.pdf', 44, 'media', 1, ['sys_language_uid' => 1, 'l10n_parent' => 105]);
        $reference('downloads/readme.txt', 44, 'media', 2, ['sys_language_uid' => 1, 'l10n_parent' => 106]);
        $reference('images/team.jpg', 44, 'media', 3, ['title' => 'Teamfoto (JPEG)', 'sys_language_uid' => 1, 'l10n_parent' => 107]);
    }

    /**
     * The page "Login" with the login form of the sitepackage, the page "Members" and a content
     * element of the page "About us" for the frontend user "member" of the group "Members".
     */
    private function provideLogin(): void
    {
        $pool = $this->get(ConnectionPool::class);
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('FE')->getHashedPassword('password');
        $pool->getConnectionForTable('fe_groups')->insert('fe_groups', ['uid' => 1, 'pid' => 0, 'title' => 'Members']);
        $pool->getConnectionForTable('fe_users')->insert('fe_users', ['uid' => 1, 'pid' => 0, 'username' => 'member', 'password' => $hash, 'usergroup' => '1']);
        $pages = $pool->getConnectionForTable('pages');
        $page = $pages->select(['*'], 'pages', ['uid' => 2])->fetchAssociative();
        $pages->insert('pages', array_replace($page, ['uid' => 30, 'sorting' => 1160, 'title' => 'Login', 'slug' => '/login']));
        $pages->insert('pages', array_replace($page, ['uid' => 31, 'sorting' => 1170, 'title' => 'Members', 'slug' => '/members', 'fe_group' => '1']));
        $content = $pool->getConnectionForTable('tt_content');
        $element = ['colPos' => 0, 'CType' => 'text', 'frame_class' => 'default', 'tstamp' => 1733400000, 'crdate' => 1733400000];
        $content->insert('tt_content', $element + ['uid' => 50, 'pid' => 31, 'sorting' => 256, 'header' => 'Members', 'bodytext' => '<p>Only members see this page.</p>']);
        $content->insert('tt_content', $element + ['uid' => 51, 'pid' => 2, 'sorting' => 512, 'header' => 'For members', 'bodytext' => '<p>Only members see this element.</p>', 'fe_group' => '1']);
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
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
                'SYS' => ['displayErrors' => 0, 'debugExceptionHandler' => ''] + $GLOBALS['TYPO3_CONF_VARS']['SYS'],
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
