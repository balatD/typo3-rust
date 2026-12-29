<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';

// The autoloader of the repository does not know the classes of the extension.
spl_autoload_register(static function (string $class): void {
    $prefix = 'BK2K\\BootstrapPackage\\';
    $file = __DIR__ . '/../../../var/oracle/bootstrap_package/Classes/' . str_replace('\\', '/', substr($class, strlen($prefix))) . '.php';
    if (str_starts_with($class, $prefix) && is_file($file)) {
        require $file;
    }
});

/**
 * Records the fields of bootstrap_package in forms whose items, wizard and titles are PHP code.
 *
 * The original has to be in var/oracle/bootstrap_package, see BootstrapPackageOracleTest. A copy with only
 * the icons of oracle/Extensions/bootstrap_package is used, as each of the hundreds is in the form.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/bootstrap-package/oracle/BootstrapPackageBackendOracleTest.php
 */
final class BootstrapPackageBackendOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = '../../../bootstrap-package/tests/fixtures/backend.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'filelist', 'rte_ckeditor', 'seo', 'extensionmanager', 'install', 'form'];

    protected array $testExtensionsToLoad = ['var/oracle/icons/bootstrap_package'];

    private const ICONS = 'EXT:bootstrap_package/Resources/Public/Images/Icons/';

    public static function setUpBeforeClass(): void
    {
        parent::setUpBeforeClass();
        $icons = '/Resources/Public/Images/Icons';
        $root = dirname(__DIR__, 3) . '/var/oracle';
        $commands = [
            ['rm', '-rf', $root . '/icons'],
            ['mkdir', '-p', $root . '/icons'],
            ['cp', '-R', $root . '/bootstrap_package', $root . '/icons/'],
            ['rm', '-rf', $root . '/icons/bootstrap_package' . $icons],
            ['cp', '-R', __DIR__ . '/Extensions/bootstrap_package' . $icons, $root . '/icons/bootstrap_package' . $icons],
            // The addresses of the icons have this time
            ['find', $root . '/icons/bootstrap_package/Resources/Public', '-exec', 'touch', '-d', '@1733300000', '{}', '+'],
        ];
        foreach ($commands as $command) {
            exec(implode(' ', array_map(escapeshellarg(...), $command)), $output, $status);
            self::assertSame(0, $status, $command[0]);
        }
    }

    protected function setUp(): void
    {
        parent::setUp();
        $pool = $this->get(ConnectionPool::class);
        $pages = $pool->getConnectionForTable('pages');
        $pages->update('pages', ['nav_icon_set' => self::ICONS . 'Ionicons/', 'nav_icon_identifier' => self::ICONS . 'Ionicons/plus.svg'], ['uid' => 2]);
        $pages->update('pages', ['nav_icon_set' => 'EXT:other/', 'nav_icon_identifier' => 'x'], ['uid' => 4]);
        $content = $pool->getConnectionForTable('tt_content');
        $content->insert('tt_content', ['uid' => 9001, 'pid' => 2, 'CType' => 'texticon', 'header' => 'Icon', 'icon_set' => self::ICONS . 'Glyphicons/', 'icon' => self::ICONS . 'Glyphicons/adjust.svg']);
        $content->insert('tt_content', ['uid' => 9002, 'pid' => 2, 'CType' => 'timeline', 'header' => 'Timeline', 'tx_bootstrappackage_timeline_item' => 2]);
        foreach ([1 => ['2026-12-30 10:11:12', 'New <b> & "x"'], 2 => [null, '']] as $uid => [$date, $header]) {
            $content->insert('tx_bootstrappackage_timeline_item', ['uid' => $uid, 'pid' => 2, 'tt_content' => 9002, 'date' => $date, 'header' => $header]);
        }
    }

    protected function environment(): array
    {
        return parent::environment() + ['uniqueIds' => true, 'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize()];
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $start = [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                'login_status' => 'login', 'username' => 'admin', 'p_field' => '', 'userident' => self::PASSWORD, 'loginRefresh' => '', '__RequestToken' => '{requestToken}', 'commandLI' => '',
            ]]],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]],
        ];
        $edit = static fn(string $table, int $uid, array $fields): array => [
            'GET',
            $https . '/typo3/record/edit?token={token:/typo3/record/edit}&' . http_build_query(['edit' => [$table => [$uid => 'edit']], 'columnsOnly' => [$table => $fields], 'returnUrl' => '/typo3/module/content/records?id=2']),
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $icons = ['nav_title', 'nav_icon_set', 'nav_icon_identifier'];
        yield 'icons of pages' => [[...$start, $edit('pages', 1, $icons), $edit('pages', 2, $icons), $edit('pages', 4, $icons)]];
        yield 'icons of content' => [[...$start, $edit('tt_content', 9001, ['header', 'icon_set', 'icon'])]];
        yield 'titles of a timeline' => [[...$start, $edit('tt_content', 9002, ['header', 'tx_bootstrappackage_timeline_item'])]];
    }
}
