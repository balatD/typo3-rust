<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Redirects;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\RustOracle\Backend\BackendModulesOracleTest;
use TYPO3\CMS\RustOracle\Extbase\ExtbaseRecording;
use TYPO3\TestingFramework\Core\Testbase;

require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';
require_once __DIR__ . '/../../extbase/oracle/ExtbaseRecording.php';
// The container of the fixture extension needs its classes
require_once __DIR__ . '/Extensions/rust_oracle_redirects/Classes/Listeners.php';
require_once __DIR__ . '/Extensions/rust_oracle_redirects/Classes/CommandController.php';

/**
 * What the recordings of EXT:redirects share: three sites with hosts, redirects of all types and users with different
 * rights. `uid 1-11` of `Fixtures/redirects.csv` are there from the start.
 */
abstract class RedirectsRecording extends BackendModulesOracleTest
{
    use ExtbaseRecording;

    protected const HTTPS = 'https://localhost';

    protected const FILE_CONTENTS = [
        'fileadmin/public/document.txt' => "Public.\n",
        'fileadmin/secret/document.txt' => "Secret.\n",
    ];

    /** The page cache has to outlive a request, as the redirects are in it. */
    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Redirects',
            'features' => ['redirects.hitCount' => true],
            'caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]],
        ],
        'GFX' => ['processor_enabled' => false],
    ];

    protected const SITES = [
        'second' => [
            'rootPageId' => 100,
            'base' => 'https://second.example/',
            'baseVariants' => [['base' => 'https://staging.second.example/', 'condition' => 'applicationContext == "Production/Staging"']],
            'languages' => [
                ['title' => 'English', 'enabled' => true, 'languageId' => 0, 'base' => '/', 'locale' => 'en_US.UTF-8', 'navigationTitle' => 'English', 'flag' => 'us'],
                [
                    'title' => 'Deutsch', 'enabled' => true, 'languageId' => 1, 'base' => 'https://zweite.example/', 'locale' => 'de_DE.UTF-8', 'navigationTitle' => 'Deutsch', 'flag' => 'de',
                    'fallbackType' => 'fallback', 'fallbacks' => '0',
                    'baseVariants' => [['base' => 'zweite-staging.example/path', 'condition' => 'applicationContext == "Production/Staging"']],
                ],
            ],
        ],
        'third' => [
            'rootPageId' => 200,
            'base' => 'https://third.example/',
            'languages' => [
                ['title' => 'English', 'enabled' => true, 'languageId' => 0, 'base' => '/', 'locale' => 'en_US.UTF-8', 'navigationTitle' => 'English', 'flag' => 'us'],
            ],
        ],
    ];

    protected function setUp(): void
    {
        array_push($this->coreExtensionsToLoad, 'redirects');
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/Fixtures/redirects.csv');
        foreach (static::SITES as $identifier => $configuration) {
            $this->writeSiteConfiguration($identifier, $configuration);
        }
        foreach (self::FILE_CONTENTS as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, $content);
        }
        $pool = $this->get(ConnectionPool::class);
        foreach ([1 => '/public', 2 => '/secret'] as $uid => $folder) {
            $pool->getConnectionForTable('sys_file')->update('sys_file', [
                'identifier_hash' => sha1($folder . '/document.txt'), 'folder_hash' => sha1($folder), 'sha1' => sha1(ucfirst(substr($folder, 1)) . ".\n"),
            ], ['uid' => $uid]);
        }
        foreach (['pages', 'sys_redirect'] as $table) {
            // PostgreSQL counts rows with a given uid only then, and the replay continues behind them
            Testbase::resetTableSequences($pool->getConnectionForTable($table), $table);
        }
        self::switchCli(false);
    }

    protected function tearDown(): void
    {
        self::switchCli(true);
        parent::tearDown();
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['cli'] = false;
        $environment['uniqueIds'] = true;
        $environment['files'] += self::FILE_CONTENTS;
        foreach (static::SITES as $identifier => $configuration) {
            $environment['sites'][$identifier] = file_get_contents($this->instancePath . '/typo3conf/sites/' . $identifier . '/config.yaml');
        }
        $environment['confVars']['EXTCONF']['extbase'] = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'];
        $environment['persistenceClasses'] = self::persistenceClasses($this->get(PackageManager::class));
        $options = $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS'];
        $withoutMethod = static fn(string $function): string => explode('->', $function)[0];
        foreach (['processDatamapClass', 'processCmdmapClass', 'checkModifyAccessList', 'clearCachePostProc'] as $list) {
            $environment['dataHandlerHooks'][$list] = array_map($withoutMethod, array_values($options['t3lib/class.t3lib_tcemain.php'][$list] ?? []));
        }
        // With the classes, by which the middleware of the extension is found
        $environment['middlewares']['frontend'] = $this->get(MiddlewareStackResolver::class)->resolve('frontend')->getArrayCopy();
        $environment['evaluations'] = $options['tce']['formevals'] ?? [];
        return $environment;
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = parent::observedTables();
        foreach ([
            'sys_redirect' => '*',
            'sys_history' => 'uid, tablename, recuid, actiontype, userid, history_data, correlation_id',
            'pages' => 'uid, pid, title, slug, hidden, deleted, sys_language_uid',
        ] as $table => $columns) {
            $tables[$table] = $connection->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY uid')->fetchAllAssociative();
        }
        return $tables;
    }

    /** The bodies of requests that are not compared are only read while recording. */
    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $file = __DIR__ . '/../tests/fixtures/' . basename(static::FIXTURE);
        $recording = json_decode((string)file_get_contents($file));
        static::verify($recording->scenarios);
        file_put_contents($file, json_encode($recording, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n");
    }

    /**
     * What the scenarios have to achieve, so that a recording is not just the same refusal again and again.
     */
    protected static function verify(\stdClass $scenarios): void {}

    protected static function achieved(bool $condition, string $what): void
    {
        if (!$condition) {
            throw new \RuntimeException('The recording does not show: ' . $what, 1766900000);
        }
    }

    /**
     * Each request two seconds after the one before: the DataHandler repeats the errors its user caused in the same second.
     */
    protected static function timed(array ...$parts): array
    {
        $steps = array_merge(...$parts);
        foreach ($steps as $index => &$step) {
            $step[2] = ($step[2] ?? []) + ['time' => 2 * $index];
        }
        return $steps;
    }

    protected static function login(string $username, int $page = 102): array
    {
        return [
            ['GET', self::HTTPS . '/typo3/login', ['compare' => false]],
            ['POST', self::HTTPS . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                'login_status' => 'login',
                'username' => $username,
                'p_field' => '',
                'userident' => self::PASSWORD,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ]]],
            ['GET', self::HTTPS . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => self::HTTPS . '/typo3/login'], 'compare' => false]],
            ['GET', self::HTTPS . '/typo3/module/content/records?token={token:/typo3/module/content/records}&id=' . $page, ['headers' => ['Referer' => self::HTTPS . '/typo3/main'], 'compare' => false]],
        ];
    }

    protected static function request(string $path, string $query = '', ?array $body = null, array $options = []): array
    {
        return [
            $body === null ? 'GET' : 'POST',
            self::HTTPS . $path . '?token={token:' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            $options + ['headers' => ['Referer' => self::HTTPS . '/typo3/main']] + ($body !== null ? ['body' => $body] : []),
        ];
    }

    protected static function commit(array $body, array $options = []): array
    {
        return self::request('/typo3/record/commit', 'redirect=/typo3/main', $body, $options);
    }

    protected static function save(string $id, array $fields): array
    {
        return self::commit(['data' => ['sys_redirect' => [$id => $fields]]]);
    }

    protected static function command(string $id, string $command, mixed $value = '1'): array
    {
        return self::commit(['cmd' => ['sys_redirect' => [$id => [$command => $value]]]]);
    }
}
