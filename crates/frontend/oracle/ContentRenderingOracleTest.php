<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Resource\ResourceFactory;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequest;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records complete frontend responses of a site with the `typo3/fluid-styled-content` set
 * and a PAGEVIEW sitepackage: menus, language menu, breadcrumb, typolinks and content
 * elements of all types, in English and German with fallbacks. The pages below "Storage" show
 * images and files of `fileadmin/` (galleries of all positions, media renderers, uploads,
 * file links, the FAL ViewHelpers and the content objects FILES, IMAGE and IMG_RESOURCE).
 *
 * ImageMagick runs through wrapper scripts that log their arguments and keep their output, so
 * that the Rust replay can stand in for the binaries; the database is recorded before the request.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ContentRenderingOracleTest.php
 */
final class ContentRenderingOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF8'],
        'FR' => ['id' => 2, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content'];
    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_content',
    ];

    private const MTIME = 1733300000;
    private const BINARIES = ['gm', 'convert', 'identify', 'composite'];
    /** The wrappers of the binaries; the configuration of sub requests is read from files. */
    private const PROCESSOR_PATH = '/tmp/typo3-content-oracle-processor/';

    protected array $configurationToUseInTestInstance = [
        'GFX' => [
            'processor' => 'ImageMagick',
            'processor_path' => self::PROCESSOR_PATH,
        ],
    ];

    /** The files of `fileadmin/` in the order they are indexed (sys_file uid 1, 2, …). */
    private const FILES = [
        'images/team.jpg' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/team-t3board10.jpg',
        'images/portrait.jpg' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/kasper-skarhoj1.jpg',
        'images/logo.png' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/typo3-logo.png',
        'images/small.jpg' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.jpg',
        'images/small.gif' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.gif',
        'media/movie.mp4' => 'typo3/sysext/fluid/Tests/Functional/Fixtures/ViewHelpers/Link/FileViewHelper/Folders/fileadmin/user_upload/example.mp4',
        'media/clip.youtube' => ['content' => "dQw4w9WgXcQ\n"],
        'media/talk.vimeo' => ['content' => "143018597/abcdef1234\n"],
        'media/sound.mp3' => ['content' => "ID3\x03\x00\x00\x00\x00\x00\x00"],
        'documents/report.pdf' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.pdf',
        'documents/notes.txt' => ['content' => "Notes of the oracle\n"],
    ];

    /** The metadata of the default language by sys_file uid. */
    private const METADATA = [
        1 => ['title' => 'The team', 'description' => 'The team at work', 'alternative' => 'Team photo'],
        2 => ['title' => 'Portrait', 'alternative' => 'Kasper'],
        3 => ['alternative' => 'TYPO3 logo'],
        10 => ['title' => 'Annual report', 'description' => 'The report of the year'],
        11 => ['description' => 'Some notes'],
    ];

    /** German metadata: uid of the translation, file, overridden fields. */
    private const METADATA_TRANSLATIONS = [
        [101, 1, ['title' => 'Das Team', 'description' => 'Das Team bei der Arbeit', 'alternative' => 'Teamfoto']],
        [110, 10, ['title' => 'Jahresbericht', 'description' => 'Bericht des Jahres']],
        [111, 11, ['title' => 'Notizen', 'description' => 'Einige Notizen']],
    ];

    private static array $environment = [];
    private static array $scenarios = [];

    public static function scenarios(): \Generator
    {
        $base = 'https://website.local';
        foreach ([
            'home' => '/',
            'content elements' => '/content',
            'child page' => '/content/child',
            'menu elements' => '/menus',
            'rich text' => '/rich-text',
            'access restrictions' => '/access',
            'two columns' => '/two-columns',
            'german home' => '/de/',
            'german content elements' => '/de/inhalt',
            'german menu elements' => '/de/menues',
            'german rich text with fallback' => '/de/fliesstext',
            'german page without translation' => '/de/two-columns',
            'french strict' => '/fr/',
            'media' => '/storage/media',
            'gallery' => '/storage/gallery',
            'downloads' => '/storage/downloads',
            'view helpers' => '/storage/view-helpers',
            'german media' => '/de/storage/medien',
            'german downloads' => '/de/storage/dateien',
            'german view helpers' => '/de/storage/ansichtshelfer',
        ] as $name => $path) {
            yield $name => [$base . $path];
        }
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(string $url): void
    {
        $this->importCSVDataSet(__DIR__ . '/ContentFixtures/content.csv');
        $this->importCSVDataSet(__DIR__ . '/ContentFixtures/flexform.csv');
        $this->provideFiles();
        $this->importCSVDataSet(__DIR__ . '/ContentFixtures/files.csv');
        $this->importCSVDataSet(__DIR__ . '/ContentFixtures/collections.csv');
        $this->importCSVDataSet(__DIR__ . '/ContentFixtures/relations.csv');
        $processorPath = self::PROCESSOR_PATH;
        $this->createWrappers($processorPath);
        $this->writeSiteConfiguration(
            'oracle',
            $this->buildSiteConfiguration(1, 'https://website.local/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
                $this->buildLanguageConfiguration('FR', '/fr/', [], 'strict'),
            ],
            [],
            ['rust-oracle/content'],
        );

        $database = $this->databaseContents();
        $response = $this->executeFrontendSubRequest(new InternalRequest($url));

        self::$scenarios[$this->dataName()] = [
            'url' => $url,
            'execTime' => $GLOBALS['EXEC_TIME'],
            'simAccessTime' => $GLOBALS['SIM_ACCESS_TIME'],
            'database' => $database,
            'sites' => $this->siteFiles(),
            'files' => $this->fileList(),
            'executions' => $this->executions($processorPath),
            'response' => [
                'status' => $response->getStatusCode(),
                'headers' => $response->getHeaders(),
                'body' => (string)$response->getBody(),
            ],
        ];
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/content-rendering.json', $json . "\n");
    }

    /**
     * All non-empty tables without restrictions; cache tables are left out.
     */
    private function databaseContents(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $contents = [];
        foreach ($connection->createSchemaManager()->listTableNames() as $table) {
            if (str_starts_with($table, 'cache_')) {
                continue;
            }
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $rows = $queryBuilder->select('*')->from($table)->executeQuery()->fetchAllAssociative();
            if ($rows !== []) {
                $contents[$table] = $rows;
            }
        }
        return $contents;
    }

    /**
     * The files of `fileadmin/` (copies of repository fixtures or literal contents) with a fixed
     * modification time, their storage and index with the metadata of the default language.
     */
    private function provideFiles(): void
    {
        $root = rtrim(ORIGINAL_ROOT, '/');
        $fileadmin = $this->instancePath . '/fileadmin/';
        GeneralUtility::rmdir($fileadmin, true);
        foreach (self::FILES as $target => $source) {
            GeneralUtility::mkdir_deep(dirname($fileadmin . $target));
            if (is_array($source)) {
                file_put_contents($fileadmin . $target, $source['content']);
            } else {
                copy($root . '/' . $source, $fileadmin . $target);
            }
            touch($fileadmin . $target, self::MTIME);
        }
        // A storage of its own: StorageRepository would otherwise create one and probe the case
        // sensitivity of the file system; no metadata extraction (online media would go online)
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
            'auto_extract_metadata' => 0,
        ]);
        foreach (array_keys(self::FILES) as $target) {
            $this->get(ResourceFactory::class)->retrieveFileOrFolderObject('fileadmin/' . $target);
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_metadata');
        foreach (self::METADATA as $file => $fields) {
            $connection->update('sys_file_metadata', $fields, ['file' => $file, 'sys_language_uid' => 0]);
        }
        // Translations copy the record of the default language, as the DataHandler localizes
        foreach (self::METADATA_TRANSLATIONS as [$uid, $file, $fields]) {
            $row = $connection->select(['*'], 'sys_file_metadata', ['file' => $file, 'sys_language_uid' => 0])->fetchAssociative();
            $connection->insert('sys_file_metadata', array_replace($row, $fields, [
                'uid' => $uid,
                'sys_language_uid' => 1,
                'l10n_parent' => $row['uid'],
            ]));
        }
    }

    /**
     * Wrappers of the binaries that log their arguments, run the real binary and keep its output.
     */
    private function createWrappers(string $path): void
    {
        GeneralUtility::rmdir($path, true);
        GeneralUtility::mkdir_deep($path . 'calls/');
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

    /**
     * The executions of the wrappers with the output files they wrote.
     */
    private function executions(string $path): array
    {
        $executions = [];
        $count = (int)file_get_contents($path . 'counter');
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
        return $executions;
    }

    /**
     * The files of `fileadmin/` before the request: repository path or base64 content, and the
     * modification time.
     */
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

    private function siteFiles(): array
    {
        $files = [];
        $path = $this->instancePath . '/typo3conf/sites/';
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($path, \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            $files[substr($file->getPathname(), strlen($path))] = file_get_contents($file->getPathname());
        }
        ksort($files);
        return $files;
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
            ];
        }
        $schema = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME)
            ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'cache_%' AND name NOT LIKE 'sqlite_%'")
            ->fetchFirstColumn();
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'context' => (string)Environment::getContext(),
            'packages' => $packages,
            'schema' => $schema,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'BE' => [
                    'fileDenyPattern' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileDenyPattern'] ?? null,
                    'fileadminDir' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileadminDir'],
                ],
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
            ],
        ];
    }
}
