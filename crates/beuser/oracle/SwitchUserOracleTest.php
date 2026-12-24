<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Beuser;

require_once __DIR__ . '/BeuserOracleTest.php';

/**
 * Records switching to another user and back, for administrators, a system maintainer and an editor,
 * what the modules of EXT:beuser answer them meanwhile, and the step-up authentication of a session
 * that goes on as another user.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/beuser/oracle/SwitchUserOracleTest.php
 */
final class SwitchUserOracleTest extends BeuserOracleTest
{
    protected const FIXTURE = '../../../beuser/tests/fixtures/switch-user.json';

    public static function scenarios(): \Generator
    {
        foreach (self::allScenarios() as $name => $scenario) {
            if (preg_match(self::SWITCHES, $name) === 1) {
                yield $name => $scenario;
            }
        }
    }
}
