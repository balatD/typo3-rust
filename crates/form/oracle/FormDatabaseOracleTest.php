<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

require_once __DIR__ . '/FormSubmissionOracleTest.php';

/**
 * Records the rows of the finisher SaveToDatabase, on each database system.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh [-d <systems>] crates/form/oracle/FormDatabaseOracleTest.php
 */
final class FormDatabaseOracleTest extends FormSubmissionOracleTest
{
    protected const FIXTURE = '../../../form/tests/fixtures/submission-database.json';

    public static function scenarios(): \Generator
    {
        yield from self::databaseScenarios();
    }
}
