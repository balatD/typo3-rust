<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Form;

require_once __DIR__ . '/FormManagerOracleTest.php';

/**
 * Records what the lists of records and files offer for forms.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormListsOracleTest.php
 */
final class FormListsOracleTest extends FormManagerOracleTest
{
    protected const FIXTURE = '../../../form/tests/fixtures/form-lists.json';

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $referer = ['headers' => ['Referer' => $https . '/typo3/main']];
        $records = static fn(string $query): array => ['GET', $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&' . $query, $referer];
        $files = static fn(string $folder, string $query = ''): array => ['GET', $https . '/typo3/module/file/list?token={token:/typo3/module/file/list}&id=' . rawurlencode($folder) . $query, $referer];
        $lists = [
            $files('1:/form_definitions/'),
            $files('1:/form_definitions/', '&viewMode=tiles'),
            $files('1:/form_definitions/team/'),
        ];
        yield 'admin lists' => [[
            ...self::open('admin'),
            $records('id=0'),
            $records('id=0&table=form_definition'),
            $records('id=0&table=form_definition&searchTerm=Contact&search_levels=0'),
            $records('id=1'),
            ...$lists,
        ]];
        foreach (['forms', 'reader'] as $user) {
            yield $user . ' lists' => [[...self::open($user), $records('id=1'), ...$lists]];
        }
    }
}
