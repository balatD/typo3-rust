<?php

declare(strict_types=1);

/*
 * Runs the upstream unit tests of TcaMigration and records each TCA they migrate, with whether it
 * was outdated: whether the TCA changed or there is a message.
 *
 * Usage: Build/Scripts/rustOracle.sh configuration migrations
 */

use TYPO3\CMS\Core\Configuration\Tca\TcaProcessingResult;

final class Recorder
{
    /** @var array<string, array> */
    public static array $calls = [];

    public static function migrate(array $tca, Closure $original): TcaProcessingResult
    {
        $isOutdated = true;
        try {
            $result = $original($tca);
            $isOutdated = $result->getTca() !== $tca || $result->getMessages() !== [];
            return $result;
        } finally {
            $json = json_encode($tca, JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION);
            self::$calls[md5($json)] = ['tca' => $tca, 'isOutdated' => $isOutdated];
        }
    }
}

chdir(dirname(__DIR__, 3));
$target = getcwd() . '/' . $argv[1];
require 'vendor/autoload.php';
ini_set('serialize_precision', '-1');
$source = file_get_contents('typo3/sysext/core/Classes/Configuration/Tca/TcaMigration.php');
$source = preg_replace('/^(final )?(readonly )?class TcaMigration/m', 'class OriginalTcaMigration', $source, -1, $count);
$count === 1 || throw new RuntimeException('the class was not found');
eval(substr($source, strlen('<?php')));
eval('namespace TYPO3\CMS\Core\Configuration\Tca;
class TcaMigration extends OriginalTcaMigration {
    public function migrate(array $tca): TcaProcessingResult {
        return \Recorder::migrate($tca, parent::migrate(...));
    }
}');

(new PHPUnit\TextUI\Application())->run([
    'phpunit', '-c', 'Build/phpunit/UnitTests.xml', '--no-progress',
    'typo3/sysext/core/Tests/Unit/Configuration/Tca/TcaMigrationTest.php',
]);

file_put_contents($target, json_encode(array_values(Recorder::$calls), JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n");
