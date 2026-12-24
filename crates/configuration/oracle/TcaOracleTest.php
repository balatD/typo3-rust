<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Configuration;

use PHPUnit\Framework\Attributes\Test;
use Psr\EventDispatcher\EventDispatcherInterface;
use Symfony\Component\DependencyInjection\Container;
use TYPO3\CMS\Core\Cache\Frontend\PhpFrontend;
use TYPO3\CMS\Core\Configuration\Event\BeforeTcaOverridesEvent;
use TYPO3\CMS\Core\Configuration\Tca\TcaFactory;
use TYPO3\CMS\Core\Console\CommandRegistry;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Resource\Driver\DriverRegistry;
use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Scheduler\EventListener\AddSchedulableCommandsAsNativeTaskTypes;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records the TCA `TcaFactory::create()` computes for sets of system extensions: each one alone
 * with its requirements, all together and those of the demo instances, some with other settings.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/TcaOracleTest.php
 */
final class TcaOracleTest extends FunctionalTestCase
{
    private const TARGET = __DIR__ . '/../tests/fixtures/tca.json';

    /** What replaces `time()` */
    private const NOW = 1700000000;

    private const MINIMAL = ['core', 'backend', 'frontend', 'extbase', 'fluid'];

    private const DEMO = ['fluid_styled_content', 'felogin', 'rte_ckeditor', 'filelist', 'info', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    private const CAMINO = ['impexp', 'theme_camino', 'rte_ckeditor', 'filelist', 'filemetadata', 'info', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $coreExtensionsToLoad = [
        'adminpanel', 'belog', 'beuser', 'dashboard', 'extensionmanager', 'felogin', 'filelist', 'filemetadata',
        'fluid_styled_content', 'form', 'impexp', 'indexed_search', 'info', 'install', 'linkvalidator', 'lowlevel', 'opendocs',
        'reactions', 'recycler', 'redirects', 'reports', 'rte_ckeditor', 'scheduler', 'seo', 'styleguide', 'sys_note',
        'theme_camino', 'tstemplate', 'viewpage', 'webhooks', 'workspaces',
    ];

    private array $tables = [];

    /**
     * The schedulable commands of the extensions, by extension.
     */
    private array $commands = [];

    #[Test]
    public function record(): void
    {
        ini_set('serialize_precision', '-1');
        $packageManager = $this->get(PackageManager::class);
        $packages = [];
        foreach ($packageManager->getActivePackages() as $key => $package) {
            if (!in_array($key, ['json_response', 'private_container'], true)) {
                $packages[$key] = $package;
            }
        }
        foreach ($this->get(CommandRegistry::class)->getSchedulableCommandsConfiguration() as $name => $command) {
            if ($command['aliasFor'] !== null) {
                continue;
            }
            $file = (new \ReflectionClass($command['serviceName']))->getFileName();
            self::assertSame(1, preg_match('#/typo3/sysext/([^/]+)/#', $file, $matches), $name);
            $this->commands[$matches[1]][$name] = $command['description'];
        }
        $extensions = $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'];
        $names = [];
        foreach ($packages as $key => $package) {
            $names[$package->getValueFromComposerManifest('name')] = $key;
        }
        $requirements = static function (array $keys) use ($packages, $names): array {
            $result = [];
            while ($keys !== []) {
                $key = array_shift($keys);
                if (isset($result[$key])) {
                    continue;
                }
                $result[$key] = true;
                foreach ($packages[$key]->getValueFromComposerManifest('require') ?? [] as $name => $_) {
                    if (isset($names[$name])) {
                        $keys[] = $names[$name];
                    }
                }
            }
            return array_values(array_filter(array_keys($packages), static fn(string $key): bool => isset($result[$key])));
        };

        $sets = [];
        foreach (array_keys($packages) as $key) {
            $sets[$key] = [$requirements([$key])];
        }
        // These name fewer requirements than they have
        foreach (['extbase', 'fluid', 'install', 'indexed_search', 'felogin', 'styleguide', 'theme_camino'] as $key) {
            $sets[$key . ' with frontend'] = [$requirements([...self::MINIMAL, $key])];
        }
        $all = array_keys($packages);
        $sets['demo'] = [$requirements([...self::MINIMAL, ...self::DEMO])];
        $sets['camino'] = [$requirements([...self::MINIMAL, ...self::CAMINO])];
        $sets['all'] = [$all];
        $settings = [
            'hidePagesIfNotTranslatedByDefault' => ['FE' => ['hidePagesIfNotTranslatedByDefault' => true]],
            'other password policies' => ['BE' => ['passwordPolicy' => 'mine'], 'FE' => ['passwordPolicy' => '']],
            'no password policies' => ['BE' => ['passwordPolicy' => null], 'FE' => ['passwordPolicy' => null]],
            'offlineMode' => ['EXTENSIONS' => ['extensionmanager' => ['offlineMode' => '1']]],
            'file extensions' => ['GFX' => ['imagefile_ext' => 'gif, png,,gif'], 'SYS' => ['mediafile_ext' => 'mp4']],
            'drivers' => ['SYS' => ['fal' => ['registeredDrivers' => [
                'Local' => ['label' => ''],
                'Other' => ['class' => \TYPO3\CMS\Core\Resource\Driver\LocalDriver::class, 'shortName' => 'x', 'label' => 'Other'],
            ]]]],
        ];
        foreach ($settings as $name => $conf) {
            $sets[$name] = [$all, $conf];
        }
        $sets['time zone'] = [$all, [], 'Etc/GMT-2'];

        // What a real instance computes
        $real = $this->normalize(fn(): array => $this->get(TcaFactory::class)->create());

        $defaults = require ORIGINAL_ROOT . 'typo3/sysext/core/Configuration/DefaultConfiguration.php';
        $recorded = [];
        foreach ($sets as $name => $set) {
            [$keys, $conf, $timezone] = $set + [1 => [], 2 => 'UTC'];
            $GLOBALS['TYPO3_CONF_VARS'] = array_replace_recursive($defaults, ['EXTENSIONS' => $extensions], $conf);
            date_default_timezone_set($timezone);
            GeneralUtility::setSingletonInstance(DriverRegistry::class, new DriverRegistry());
            try {
                $tca = $this->create(array_intersect_key($packages, array_flip($keys)));
                if ($name === 'all') {
                    self::assertSame($real, $tca);
                }
                $result = ['tca' => array_map($this->store(...), $tca)];
            } catch (\Throwable $exception) {
                $result = ['error' => $exception::class . ': ' . $exception->getMessage(), 'code' => $exception->getCode()];
            }
            $recorded[$name] = ['packages' => $keys, 'conf' => (object)$conf, 'offset' => (new \DateTimeImmutable())->getOffset()] + $result;
        }
        file_put_contents(self::TARGET, json_encode([
            'now' => self::NOW,
            'extensions' => $extensions,
            'commands' => $this->commands,
            'sets' => $recorded,
            'tables' => $this->tables,
        ], JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n");
    }

    /**
     * Tables are the same in most sets and only written once.
     */
    private function store(array $table): string
    {
        $hash = substr(md5(serialize($table)), 0, 12);
        $this->tables[$hash] = $table;
        return $hash;
    }

    private function create(array $packages): array
    {
        $packageManager = $this->createStub(PackageManager::class);
        $packageManager->method('getActivePackages')->willReturn($packages);
        $packageManager->method('isPackageActive')->willReturnCallback(static fn(string $key): bool => isset($packages[$key]));
        $packageManager->method('getPackage')->willReturnCallback(static fn(string $key) => $packages[$key]);
        $commands = new CommandRegistry(new Container());
        foreach ($this->get(CommandRegistry::class)->getSchedulableCommandsConfiguration() as $name => $command) {
            foreach (array_keys($packages) as $key) {
                if (isset($this->commands[$key][$name])) {
                    $commands->addLazyCommand($name, $command['serviceName'], $command['description'], false, true);
                }
            }
        }
        $eventDispatcher = new class (isset($packages['scheduler']) ? new AddSchedulableCommandsAsNativeTaskTypes($commands) : null) implements EventDispatcherInterface {
            public function __construct(private readonly ?AddSchedulableCommandsAsNativeTaskTypes $listener) {}
            public function dispatch(object $event): object
            {
                if ($event instanceof BeforeTcaOverridesEvent && $this->listener !== null) {
                    ($this->listener)($event);
                }
                return $event;
            }
        };
        $original = $this->get(PackageManager::class);
        ExtensionManagementUtility::setPackageManager($packageManager);
        // A missing table is a warning, after which PHP goes on with null
        set_error_handler(static fn(int $level, string $message): bool => $level === E_WARNING && str_starts_with($message, 'Undefined array key'));
        try {
            $factory = new TcaFactory($packageManager, $eventDispatcher, $this->createStub(PhpFrontend::class));
            $tca = $this->normalize($factory->create(...));
            // The files of the system extensions need no migration
            self::assertSame($tca, $this->normalize(static function () use ($factory): array {
                $tca = $factory->createNotMigrated();
                return (new \ReflectionMethod($factory, 'prepareTca'))->invoke($factory, $tca);
            }));
            return $tca;
        } finally {
            restore_error_handler();
            ExtensionManagementUtility::setPackageManager($original);
        }
    }

    /**
     * Replaces the values of `time()` and enum cases.
     */
    private function normalize(\Closure $create): array
    {
        $before = time();
        $tca = $create();
        $after = time();
        array_walk_recursive($tca, static function (mixed &$value) use ($before, $after): void {
            if ($value instanceof \BackedEnum) {
                $value = $value->value;
            }
            if (is_int($value) && $value >= $before && $value <= $after) {
                $value = self::NOW;
            }
        });
        return $tca;
    }
}
