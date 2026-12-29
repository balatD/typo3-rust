<?php

// Content of a project for the tests of the import, saved with the DataHandler as an editor would.
// Usage: seed.php <name>

declare(strict_types=1);

use TYPO3\CMS\Core\Authentication\CommandLineUserAuthentication;
use TYPO3\CMS\Core\Core\Bootstrap;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\DataHandling\DataHandler;
use TYPO3\CMS\Core\Resource\StorageRepository;
use TYPO3\CMS\Core\Utility\GeneralUtility;

$name = $argv[1];
$isClassic = $name === 'classic';
putenv('TYPO3_PATH_ROOT=/app' . ($isClassic ? '' : '/public'));
if ($isClassic) {
    $_SERVER['PWD'] = '/app';
    putenv('TYPO3_PATH_APP=/app');
}
$classLoader = require '/app/vendor/autoload.php';
SystemEnvironmentBuilder::run(0, SystemEnvironmentBuilder::REQUESTTYPE_CLI);
$container = Bootstrap::init($classLoader);
Bootstrap::initializeBackendUser(CommandLineUserAuthentication::class);
Bootstrap::initializeBackendAuthentication();
$GLOBALS['LANG'] = $container->get(\TYPO3\CMS\Core\Localization\LanguageServiceFactory::class)->create('en');

$public = Environment::getPublicPath();
$pool = GeneralUtility::makeInstance(ConnectionPool::class);

function save(array $data, array $commands = []): DataHandler
{
    $handler = GeneralUtility::makeInstance(DataHandler::class);
    $handler->start($data, $commands);
    $handler->process_datamap();
    $handler->process_cmdmap();
    if ($handler->errorLog !== []) {
        throw new RuntimeException(implode("\n", $handler->errorLog));
    }
    return $handler;
}

// Two more storages: one in the web directory, one that is not public and outside of it.
// In classic mode there is no directory outside of it that belongs to the project.
$privatePath = $isClassic ? 'private-files' : '../private-files';
foreach (['media', $privatePath] as $directory) {
    GeneralUtility::mkdir_deep($public . '/' . $directory);
}
$storages = GeneralUtility::makeInstance(StorageRepository::class);
$default = $storages->getDefaultStorage() ?? $storages->findByUid(1);
$media = $storages->createLocalStorage('Media', 'media/', 'relative', 'In the web directory');
$private = $storages->createLocalStorage('Private', $privatePath . '/', 'relative', 'Protected files');
$pool->getConnectionForTable('sys_file_storage')->update('sys_file_storage', ['is_public' => 0], ['uid' => $private]);
// A storage whose directory is gone
$missing = $storages->createLocalStorage('Gone', 'gone/', 'relative', 'The directory does not exist');
@rmdir($public . '/gone');

$picture = imagecreatetruecolor(1200, 800);
imagefilledrectangle($picture, 100, 100, 1100, 700, (int)imagecolorallocate($picture, 240, 120, 20));
imagejpeg($picture, '/tmp/picture.jpg', 80);
imagepng($picture, '/tmp/picture.png');
file_put_contents('/tmp/notes.txt', "Notes\n");
file_put_contents('/tmp/secret.txt', "Only for members\n");
$add = static fn($storage, string $file, string $as): int => $storages->findByUid($storage)
    ->addFile($file, $storages->findByUid($storage)->getRootLevelFolder(false), $as)->getUid();
$files = [
    'jpg' => $add($default->getUid(), '/tmp/picture.jpg', 'Bild mit Umlaut äöü.jpg'),
    'png' => $add($media, '/tmp/picture.png', 'picture.png'),
    'txt' => $add($default->getUid(), '/tmp/notes.txt', 'notes.txt'),
    'secret' => $add($private, '/tmp/secret.txt', 'secret.txt'),
];

$root = (int)$pool->getConnectionForTable('pages')
    ->executeQuery("SELECT uid FROM pages WHERE is_siteroot = 1 AND title NOT LIKE 'styleguide%' ORDER BY uid")->fetchOne();
$page = static fn(string $title, array $more = []): array => $more + ['pid' => $root, 'title' => $title, 'hidden' => 0];
$ids = save([
    'pages' => [
        'NEWlast' => $page('Hidden page', ['hidden' => 1]),
        'NEWmissing' => $page('Nothing here', ['nav_hide' => 1, 'slug' => '/nothing-here']),
        'NEWfolder' => $page('Users', ['doktype' => 254]),
        'NEWexternal' => $page('Elsewhere', ['doktype' => 3, 'url' => 'https://example.com/']),
        'NEWshortcut' => $page('Shortcut', ['doktype' => 4, 'shortcut' => 'NEWtexts']),
        'NEWcontact' => $page('Contact'),
        'NEWmembers' => $page('Members only', ['fe_group' => '-2']),
        'NEWlogin' => $page('Login'),
        'NEWfiles' => $page('Files'),
        'NEWtexts' => $page('Texts & links', ['description' => 'All about texts', 'slug' => '/texts']),
        'NEWchild' => ['pid' => 'NEWtexts', 'title' => 'A page below', 'hidden' => 0],
    ],
    'fe_groups' => ['NEWgroup' => ['pid' => 'NEWfolder', 'title' => 'Members']],
    'sys_category' => ['NEWcategory' => ['pid' => $root, 'title' => 'News']],
    'be_groups' => ['NEWeditors' => ['pid' => 0, 'title' => 'Editors', 'tables_modify' => 'pages,tt_content']],
])->substNEWwithIDs;

$more = save([
    'fe_users' => ['NEWuser' => [
        'pid' => $ids['NEWfolder'], 'username' => 'member', 'password' => 'Member.2026x', 'usergroup' => (string)$ids['NEWgroup'],
        'email' => 'member@example.com', 'name' => 'Mia Müller',
    ]],
    'be_users' => ['NEWeditor' => [
        'pid' => 0, 'username' => 'editor', 'password' => 'Editor.2026x', 'usergroup' => (string)$ids['NEWeditors'], 'disable' => 0,
    ]],
    'tt_content' => [
        'NEWform' => ['pid' => $ids['NEWcontact'], 'CType' => 'form_formframework', 'header' => 'Write to us',
            'pi_flexform' => ['data' => ['sDEF' => ['lDEF' => [
                'settings.persistenceIdentifier' => ['vDEF' => $default->getUid() . ':/form_definitions/contact.form.yaml'],
            ]]]]],
        'NEWloginform' => ['pid' => $ids['NEWlogin'], 'CType' => 'felogin_login', 'header' => 'Log in',
            'pi_flexform' => ['data' => ['sDEF' => ['lDEF' => ['settings.pages' => ['vDEF' => (string)$ids['NEWfolder']]]]]]],
        'NEWmembertext' => ['pid' => $ids['NEWmembers'], 'CType' => 'text', 'header' => 'Welcome', 'bodytext' => '<p>For members.</p>'],
        'NEWmissingtext' => ['pid' => $ids['NEWmissing'], 'CType' => 'text', 'header' => 'This page is missing', 'bodytext' => '<p>Sorry.</p>'],
        'NEWimage' => ['pid' => $ids['NEWfiles'], 'CType' => 'textmedia', 'header' => 'A picture', 'bodytext' => '<p>From two storages</p>',
            'assets' => 'NEWref1,NEWref2'],
        'NEWuploads' => ['pid' => $ids['NEWfiles'], 'CType' => 'uploads', 'header' => 'Downloads', 'media' => 'NEWref3,NEWref4'],
        'NEWmenu' => ['pid' => $root, 'CType' => 'menu_subpages', 'header' => 'Everything', 'pages' => (string)$root],
        'NEWfuture' => ['pid' => $root, 'CType' => 'text', 'header' => 'Until 2100', 'bodytext' => '<p>Long</p>', 'endtime' => 4102444800],
        'NEWpast' => ['pid' => $root, 'CType' => 'text', 'header' => 'Over', 'bodytext' => '<p>Not shown</p>', 'endtime' => 1000000000],
        'NEWtext' => ['pid' => $ids['NEWtexts'], 'CType' => 'text', 'header' => 'Links 🎉', 'categories' => (string)$ids['NEWcategory'],
            'bodytext' => '<p>To a <a href="t3://page?uid=' . $ids['NEWlogin'] . '">page</a>, a <a href="t3://file?uid=' . $files['txt']
                . '">file</a>, a <a href="t3://record?identifier=category&amp;uid=' . $ids['NEWcategory']
                . '">record</a>, <a href="https://example.com/">outside</a> and by <a href="mailto:me@example.com">mail</a>. Größe: 5 €</p>'],
    ],
    'sys_file_reference' => [
        'NEWref1' => ['pid' => $ids['NEWfiles'], 'uid_local' => 'sys_file_' . $files['jpg'], 'title' => 'The first', 'alternative' => 'Orange'],
        'NEWref2' => ['pid' => $ids['NEWfiles'], 'uid_local' => 'sys_file_' . $files['png']],
        'NEWref3' => ['pid' => $ids['NEWfiles'], 'uid_local' => 'sys_file_' . $files['txt']],
        'NEWref4' => ['pid' => $ids['NEWfiles'], 'uid_local' => 'sys_file_' . $files['secret']],
    ],
    'sys_redirect' => ['NEWredirect' => ['pid' => 0, 'source_host' => '*', 'source_path' => '/old', 'target' => 't3://page?uid=' . $ids['NEWtexts'],
        'target_statuscode' => 301]],
])->substNEWwithIDs;

GeneralUtility::mkdir_deep($public . '/fileadmin/form_definitions');
copy('/seed/contact.form.yaml', $public . '/fileadmin/form_definitions/contact.form.yaml');

// The site with a second language, error handling, imports, settings and TypoScript.
$configuration = $isClassic ? '/app/typo3conf' : '/app/config';
$sites = array_filter(glob($configuration . '/sites/*'), static fn(string $site): bool => !str_contains($site, 'styleguide'));
$site = reset($sites);
$base = (string)\Symfony\Component\Yaml\Yaml::parseFile($site . '/config.yaml')['base'];
file_put_contents($site . '/config.yaml', strtr((string)file_get_contents('/seed/site.yaml'), [
    '%base%' => $base, '%root%' => (string)$root, '%missing%' => (string)$ids['NEWmissing'],
]));
copy('/seed/routes.yaml', $site . '/routes.yaml');
copy('/seed/settings.yaml', $site . '/settings.yaml');
copy('/seed/setup.typoscript', $site . '/setup.typoscript');
$pool->getConnectionForTable('sys_template')->delete('sys_template', ['pid' => $root]);
GeneralUtility::makeInstance(\TYPO3\CMS\Core\Cache\CacheManager::class)->flushCaches();
$container->get(\TYPO3\CMS\Core\Configuration\SiteConfiguration::class)->resolveAllExistingSites(false);

// Users from before: other hashes than the default, and one with a second factor. TYPO3 stores
// the hash as it is only without the DataHandler.
$bcrypt = (new \TYPO3\CMS\Core\Crypto\PasswordHashing\BcryptPasswordHash())->getHashedPassword('Bcrypt.2026x');
$argon2id = (new \TYPO3\CMS\Core\Crypto\PasswordHashing\Argon2idPasswordHash())->getHashedPassword('Second.2026x');
$users = $pool->getConnectionForTable('be_users');
$old = ['pid' => 0, 'admin' => 1, 'disable' => 0, 'options' => 3];
$users->insert('be_users', $old + ['username' => 'bcrypt', 'password' => $bcrypt]);
$users->insert('be_users', $old + [
    'username' => 'second',
    'password' => $argon2id,
    'mfa' => json_encode(['totp' => ['secret' => 'JBSWY3DPEHPK3PXP', 'active' => true, 'created' => 1700000000, 'updated' => 1700000000]]),
]);
$pool->getConnectionForTable('fe_users')->insert('fe_users', [
    'pid' => $ids['NEWfolder'], 'username' => 'bcrypt', 'password' => $bcrypt,
    'usergroup' => (string)$ids['NEWgroup'],
]);

// Translations of some pages and their content
$commands = ['pages' => [], 'tt_content' => []];
foreach (['NEWtexts', 'NEWfiles', 'NEWcontact'] as $key) {
    $commands['pages'][$ids[$key]] = ['localize' => 1];
}
save([], ['pages' => $commands['pages'] + [$root => ['localize' => 1]]]);
save([], ['tt_content' => [$more['NEWtext'] => ['localize' => 1], $more['NEWimage'] => ['localize' => 1]]]);
$connection = $pool->getConnectionForTable('pages');
$connection->update('pages', ['hidden' => 0], ['sys_language_uid' => 1]);
$pool->getConnectionForTable('tt_content')->update('tt_content', ['hidden' => 0], ['sys_language_uid' => 1]);

// The styleguide creates its pages hidden
if (!$isClassic) {
    $connection->executeStatement("UPDATE pages SET hidden = 0 WHERE tx_styleguide_containsdemo LIKE 'tx_styleguide_frontend%'");
    // Beside a site with the host in its base, one without is never found
    foreach (glob($configuration . '/sites/styleguide-demo-*/config.yaml') as $file) {
        file_put_contents($file, preg_replace('#^base: .*/(styleguide-demo-\\d+).*$#m', 'base: ' . $base . '$1', (string)file_get_contents($file)));
    }
}

// A table of an extension nobody has here, with what makes databases differ
$isMySql = !$connection->getDatabasePlatform() instanceof \Doctrine\DBAL\Platforms\SQLitePlatform;
if ($isMySql) {
    $connection->executeStatement(
        "CREATE TABLE tx_legacy_items (
            uid INT UNSIGNED NOT NULL AUTO_INCREMENT, title VARCHAR(100) NOT NULL DEFAULT '', price DECIMAL(10,2), rate DOUBLE,
            big BIGINT UNSIGNED, day DATE NOT NULL DEFAULT '0000-00-00', changed DATETIME NOT NULL DEFAULT '0000-00-00 00:00:00',
            stamp TIMESTAMP NULL, clock TIME, kind ENUM('a','b') DEFAULT 'a', data BLOB, info JSON, flag TINYINT(1), old VARCHAR(50) CHARACTER SET latin1,
            PRIMARY KEY (uid), KEY title (title(20)), UNIQUE KEY kind_title (kind, title)
        ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"
    );
    $connection->executeStatement("SET SESSION sql_mode = ''");
    $connection->executeStatement(
        "INSERT INTO tx_legacy_items VALUES (7, 'O''Neill; -- \"quoted\"\\nline', 12.50, 0.1, 18446744073709551615, '0000-00-00', '0000-00-00 00:00:00',
            NULL, '26:30:00', 'b', x'ff00fe80', '{\"b\": 1, \"a\": [true, null]}', 1, 'Größe'),
        (4000, 'ä 🎉', NULL, 1e300, 0, '9999-12-31', '2042-05-06 07:08:09', '2026-12-24 18:00:00', '-01:00:00', 'a', '', NULL, 0, NULL)"
    );
} else {
    $connection->executeStatement(
        "CREATE TABLE tx_legacy_items (uid INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, title VARCHAR(100) DEFAULT '' NOT NULL, price NUMERIC(10,2),
            rate DOUBLE PRECISION, day DATE, changed DATETIME, data BLOB, info CLOB)"
    );
    $connection->executeStatement(
        "INSERT INTO tx_legacy_items VALUES (7, 'O''Neill', 12.5, 0.1, '0000-00-00', '2042-05-06 07:08:09', x'ff00fe80', '{\"b\": 1}'),
        (4000, 'ä 🎉', NULL, 1e300, NULL, NULL, x'', NULL)"
    );
}

// What people write by hand
$settings = $configuration . '/system/additional.php';
copy('/seed/additional.php', $settings);
echo 'root page ', $root, ', pages ', implode(' ', $ids), "\n";
