<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

require_once __DIR__ . '/LiveSearchOracleTest.php';

/**
 * Records listeners of an extension for the live search.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/LiveSearchListenersOracleTest.php
 */
final class LiveSearchListenersOracleTest extends LiveSearchOracleTest
{
    protected const FIXTURE = 'live-search-listeners.json';

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_search'];

    public static function scenarios(): \Generator
    {
        $searches = array_map(self::search(...), [
            'needle',
            ...array_map(
                static fn(string $query): array => ['query' => $query, 'searchProviders' => [self::RECORDS]],
                ['outside', 'nowhere', 'fewer', 'ignored', '#content:needle', '#user:needle']
            ),
            ['query' => 'needle', 'searchProviders' => [self::PAGES, self::FILES_PROVIDER]],
            ['query' => 'nothing', 'searchProviders' => [self::PAGES]],
        ]);
        yield 'admin' => [[
            ...self::start('admin'),
            ...$searches,
            self::search(['query' => 'typed'], 'form'),
            self::search(['query' => 'typed', 'pageId' => 60], 'form'),
        ]];
        yield 'editor' => [[...self::start('editor'), ...$searches]];
    }
}
