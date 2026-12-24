<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Beuser;

require_once __DIR__ . '/BeuserOracleTest.php';

/**
 * Records the details of users and groups with uids and identifiers, which `BE.debug` shows to
 * administrators, and no password resets for administrators.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/beuser/oracle/BeuserDebugOracleTest.php
 */
final class BeuserDebugOracleTest extends BeuserOracleTest
{
    protected const FIXTURE = '../../../beuser/tests/fixtures/beuser-debug.json';

    protected array $configurationToUseInTestInstance = [
        'BE' => ['debug' => true, 'passwordResetForAdmins' => false],
        'SYS' => ['sitename' => 'Rust Users', 'systemMaintainers' => [3]],
    ];

    public static function scenarios(): \Generator
    {
        // Login, module, a user and a group, comparing both
        $steps = [];
        foreach (self::allScenarios() as $name => [$recorded]) {
            if ($name === 'admin users') {
                $steps = array_slice($recorded, 0, 4);
            } elseif ($name === 'admin details') {
                array_push($steps, $recorded[4], ...array_filter($recorded, static fn(array $step): bool => str_ends_with($step[1], 'action=showGroup&uid=2')));
            } elseif ($name === 'admin compares') {
                array_push($steps, ...array_filter($recorded, static fn(array $step): bool => preg_match('/action=(add\\w*|compare\\w*)$/', $step[1]) === 1));
            }
        }
        $reset = array_values(array_filter(
            iterator_to_array(self::allScenarios())['admin resets refused'][0],
            static fn(array $step): bool => str_contains($step[1], 'initiatePasswordReset')
        ))[0];
        $reset[2]['body']['user'] = '4';
        yield 'admin' => [[...$steps, $reset]];
    }
}
