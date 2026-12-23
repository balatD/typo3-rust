<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Server;

use Composer\Autoload\ClassLoader;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/InstanceSnapshotTrait.php';

/**
 * Writes the instance of a project with its extensions for `typo3-rust snapshot`, which passes the
 * directory with the extensions in TYPO3_RUST_SNAPSHOT.
 *
 * Content: the page "Home", a page with each plugin of the extensions and the administrator "admin"
 * with the password "password". The site uses the site sets of the extensions.
 */
final class ProjectInstanceTest extends FunctionalTestCase
{
    use InstanceSnapshotTrait;
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'rte_ckeditor', 'filelist', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'TYPO3 Rust project',
        ],
    ];

    private string $snapshot;

    protected function setUp(): void
    {
        $this->snapshot = rtrim(ORIGINAL_ROOT, '/') . '/' . getenv('TYPO3_RUST_SNAPSHOT');
        $loader = new ClassLoader();
        foreach (json_decode(file_get_contents($this->snapshot . '/extensions.json'), true) as $key) {
            $this->testExtensionsToLoad[] = getenv('TYPO3_RUST_SNAPSHOT') . '/extensions/' . $key;
            $directory = $this->snapshot . '/extensions/' . $key . '/';
            $composer = json_decode(file_get_contents($directory . 'composer.json'), true);
            // System extensions the extension requires, such as "typo3/cms-felogin".
            foreach (array_keys($composer['require'] ?? []) as $package) {
                $systemExtension = str_replace(['typo3/cms-', '-'], ['', '_'], $package);
                if (str_starts_with($package, 'typo3/cms-') && !in_array($systemExtension, [...$this->coreExtensionsToLoad, 'core', 'backend', 'frontend', 'extbase', 'fluid'], true)) {
                    $this->coreExtensionsToLoad[] = $systemExtension;
                }
            }
            foreach ($composer['autoload']['psr-4'] ?? [] as $namespace => $path) {
                $loader->addPsr4($namespace, $directory . $path);
            }
        }
        $loader->register();
        parent::setUp();
    }

    #[Test]
    public function writeSnapshot(): void
    {
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword('password');
        $this->insert('be_users', ['username' => 'admin', 'password' => $hash, 'admin' => 1, 'options' => 3]);
        // A storage of its own: StorageRepository would otherwise create one and probe the case
        // sensitivity of the file system
        $this->insert('sys_file_storage', [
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
        $page = ['doktype' => 1, 'perms_userid' => 1, 'perms_user' => 31];
        $home = $this->insert('pages', $page + ['pid' => 0, 'title' => 'Home', 'slug' => '/', 'is_siteroot' => 1]);
        $this->insert('tt_content', ['pid' => $home, 'CType' => 'text', 'header' => 'Hello from TYPO3 Rust']);
        $sorting = 0;
        foreach ($GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase']['extensions'] ?? [] as $extension => $configuration) {
            foreach (array_keys($configuration['plugins'] ?? []) as $plugin) {
                $type = strtolower($extension . '_' . $plugin);
                $uid = $this->insert('pages', $page + ['pid' => $home, 'title' => $extension . ' ' . $plugin, 'slug' => '/' . str_replace('_', '-', $type), 'sorting' => ++$sorting]);
                $this->insert('tt_content', ['pid' => $uid, 'CType' => $type, 'pages' => (string)$uid]);
            }
        }

        $sets = ['typo3/fluid-styled-content'];
        $page = "page = PAGE\npage.10 < styles.content.get\n";
        foreach (glob($this->snapshot . '/extensions/*/Configuration/Sets/*/config.yaml') as $file) {
            $sets[] = \Symfony\Component\Yaml\Yaml::parseFile($file)['name'];
            foreach (glob(dirname($file) . '/*.typoscript') as $typoScript) {
                if (preg_match('/=\s*PAGE\b/', file_get_contents($typoScript))) {
                    $page = '';
                }
            }
        }
        $this->writeSiteConfiguration('main', $this->buildSiteConfiguration($home, '/'), [$this->buildDefaultLanguageConfiguration('EN', '/')], [], $sets);

        $target = $this->snapshot . '/instance';
        GeneralUtility::mkdir_deep($target . '/typo3conf/sites/main');
        GeneralUtility::mkdir_deep($target . '/typo3temp');
        GeneralUtility::mkdir_deep($target . '/fileadmin/user_upload');
        copy($this->instancePath . '/typo3conf/sites/main/config.yaml', $target . '/typo3conf/sites/main/config.yaml');
        if ($page !== '') {
            file_put_contents($target . '/typo3conf/sites/main/setup.typoscript', $page);
        }
        $this->writeInstance($target);
    }

    private function insert(string $table, array $fields): int
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable($table);
        $connection->insert($table, $fields);
        return (int)$connection->lastInsertId();
    }
}
