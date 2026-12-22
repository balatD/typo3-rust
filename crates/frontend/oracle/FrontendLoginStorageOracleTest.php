<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

require_once __DIR__ . '/FrontendLoginOracleTest.php';

/**
 * The request sequences with EXT:felogin, whose event listener takes the storage pages of the
 * users from the request token.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/FrontendLoginStorageOracleTest.php
 */
final class FrontendLoginStorageOracleTest extends FrontendLoginOracleTest
{
    protected const FIXTURE = 'frontend-login-storage.json';

    protected array $coreExtensionsToLoad = ['felogin'];

    public static function scenarios(): \Generator
    {
        $home = self::get_('/');
        foreach (['20', '0', '0, 20', '99', ''] as $pid) {
            foreach (['stored', 'member'] as $user) {
                yield 'user "' . $user . '" with storage pages "' . $pid . '"' => [
                    [$home, self::login($user), $home],
                    [],
                    ['page.40.pid = ' . $pid],
                ];
            }
        }
        yield 'request token without storage pages' => [[$home, self::login('stored'), $home]];
        yield 'missing request token' => [[$home, self::post(['__RequestToken' => ''] + self::LOGIN), $home]];
        yield 'storage page check disabled' => [
            [$home, self::login('stored')],
            ['FE' => ['checkFeUserPid' => false]],
            ['page.40.pid = 99'],
        ];
    }
}
