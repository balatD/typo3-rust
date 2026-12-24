<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Configuration;

use PHPUnit\Framework\Attributes\Test;
use Psr\EventDispatcher\EventDispatcherInterface;
use TYPO3\CMS\Core\Cache\Frontend\PhpFrontend;
use TYPO3\CMS\Core\Configuration\Tca\TcaFactory;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;

require_once __DIR__ . '/AbstractExtensionSetsTestCase.php';

/**
 * Records what TYPO3 makes of the PHP configuration of the extension `test_conversion`, whose YAML
 * files are written by the converter (`oracle/converted.php`).
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/ConversionOracleTest.php
 */
final class ConversionOracleTest extends AbstractExtensionSetsTestCase
{
    private const TARGET = __DIR__ . '/../tests/fixtures/conversion.json';

    protected array $coreExtensionsToLoad = ['form', 'seo'];
    protected array $testExtensionsToLoad = ['crates/configuration/oracle/Extensions/test_conversion'];

    protected function setUp(): void
    {
        $loader = new \Composer\Autoload\ClassLoader();
        $loader->addPsr4('TYPO3Tests\\TestConversion\\', __DIR__ . '/Extensions/test_conversion/Classes');
        $loader->register();
        parent::setUp();
    }

    #[Test]
    public function record(): void
    {
        ini_set('serialize_precision', '-1');
        $minimal = ['core', 'extbase', 'fluid', 'frontend', 'test_conversion'];
        $debug = ['BE' => ['debug' => true]];
        $cases = [
            'core only' => [['core', 'test_conversion'], []],
            'minimal' => [$minimal, []],
            'form' => [[...$minimal, 'form'], []],
            'seo' => [[...$minimal, 'seo'], []],
            'seo with debug' => [[...$minimal, 'seo'], $debug],
            'debug' => [$minimal, $debug],
            'frontend debug' => [$minimal, ['FE' => ['debug' => 1]]],
            'disabled' => [$minimal, ['EXTENSIONS' => ['test_conversion' => ['enabled' => '0', 'view' => ['name' => 'Own']]]]],
            'values exist' => [$minimal, [
                'BE' => ['passwordPolicy' => ''],
                'EXTCONF' => ['test_conversion' => ['first' => 'own', 'text' => 'own', 'list' => ['own']]],
                'RTE' => ['Presets' => ['test' => 'own']],
                'SYS' => ['caching' => ['cacheConfigurations' => ['test' => ['own' => 1], 'other' => ['own' => 1]]]],
            ]],
        ];
        $recorded = [];
        foreach ([['TEST_CONVERSION' => '1'], []] as $env) {
            putenv('TEST_CONVERSION' . ($env === [] ? '' : '=1'));
            foreach ($cases as $name => [$keys, $settings]) {
                $globals = $this->load($keys, $settings, '');
                $recorded[$name . ($env === [] ? ' without env' : '')] = [
                    'packages' => array_keys($this->packageManager($keys)->getActivePackages()),
                    'settings' => (object)$settings,
                    'env' => (object)$env,
                    'conf' => array_map($this->store(...), $this->changed($globals['TYPO3_CONF_VARS'], $this->load(array_diff($keys, ['test_conversion']), $settings, '')['TYPO3_CONF_VARS'])),
                    'tca' => array_map($this->store(...), $this->tca($keys, $globals['TYPO3_CONF_VARS'])),
                ];
            }
        }
        file_put_contents(self::TARGET, json_encode([
            'context' => (string)Environment::getContext(),
            'listeners' => $this->listeners('TYPO3Tests\\TestConversion\\'),
            'cases' => $recorded,
            'parts' => $this->parts,
        ], JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n");
    }

    /**
     * The groups the extension changes.
     */
    private function changed(array $conf, array $without): array
    {
        return array_filter($conf, static fn(mixed $value, string $group): bool => $value !== ($without[$group] ?? null), ARRAY_FILTER_USE_BOTH);
    }

    /**
     * The final TCA of the tables the extension changes.
     */
    private function tca(array $keys, array $confVars): array
    {
        $GLOBALS['TYPO3_CONF_VARS'] = $confVars;
        $packageManager = $this->packageManager($keys);
        $original = $this->get(PackageManager::class);
        ExtensionManagementUtility::setPackageManager($packageManager);
        // Its TCA is outdated on purpose
        set_error_handler(static fn(int $level): bool => $level === E_USER_DEPRECATED);
        try {
            $dispatcher = $this->createStub(EventDispatcherInterface::class);
            $dispatcher->method('dispatch')->willReturnArgument(0);
            $tca = (new TcaFactory($packageManager, $dispatcher, $this->createStub(PhpFrontend::class)))->create();
        } finally {
            restore_error_handler();
            ExtensionManagementUtility::setPackageManager($original);
        }
        array_walk_recursive($tca, static function (mixed &$value): void {
            $value = $value instanceof \BackedEnum ? $value->value : $value;
        });
        return array_intersect_key($tca, ['pages' => true, 'tt_content' => true, 'tx_testconversion_item' => true]);
    }
}
