<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Configuration;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Core\Environment;

require_once __DIR__ . '/AbstractExtensionSetsTestCase.php';

/**
 * Records what TYPO3 makes of the extension `test_reader`, whose PHP configuration the Rust code
 * reads without PHP and the converter does not understand.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/ReaderOracleTest.php
 */
final class ReaderOracleTest extends AbstractExtensionSetsTestCase
{
    protected array $testExtensionsToLoad = ['crates/configuration/oracle/Extensions/test_reader'];

    #[Test]
    public function record(): void
    {
        ini_set('serialize_precision', '-1');
        $minimal = ['core', 'extbase', 'fluid', 'frontend', 'test_reader'];
        $configuration = ['enabled' => '0', 'name' => '', 'nothing' => 'x', 'view' => ['name' => 'Own']];
        $cases = [
            'core only' => [['core', 'test_reader'], []],
            'minimal' => [$minimal, []],
            'configured' => [$minimal, ['EXTENSIONS' => ['test_reader' => $configuration]]],
        ];
        $recorded = [];
        foreach ($cases as $name => [$keys, $settings]) {
            $conf = $this->load($keys, $settings, '')['TYPO3_CONF_VARS'];
            self::assertCount(3, $conf['EXTCONF']['test_reader']['versions'], $name);
            $without = $this->load(array_diff($keys, ['test_reader']), $settings, '')['TYPO3_CONF_VARS'];
            $recorded[$name] = [
                'packages' => array_keys($this->packageManager($keys)->getActivePackages()),
                'settings' => (object)$settings,
                'env' => (object)[],
                'conf' => array_map($this->store(...), $this->changed($conf, $without)),
                'tca' => array_map($this->store(...), $this->tca($keys, $conf, ['tt_content'])),
            ];
        }
        file_put_contents(__DIR__ . '/../tests/fixtures/reader.json', json_encode([
            'context' => (string)Environment::getContext(),
            'cases' => $recorded,
            'parts' => $this->parts,
        ], JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n");
    }
}
