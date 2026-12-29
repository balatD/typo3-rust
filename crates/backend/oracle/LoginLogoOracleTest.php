<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

require_once __DIR__ . '/BackendLoginOracleTest.php';

/**
 * Records the login page with a logo that has links and scripts.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/LoginLogoOracleTest.php
 */
final class LoginLogoOracleTest extends BackendLoginOracleTest
{
    protected const FIXTURE = 'login-logo.json';

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_logo'];

    public static function scenarios(): \Generator
    {
        yield 'logo with links' => [[['GET', 'https://localhost/typo3/login']], [
            'EXTENSIONS' => ['backend' => ['loginLogo' => 'EXT:rust_oracle_logo/Resources/Public/linked.svg']],
        ]];
    }
}
