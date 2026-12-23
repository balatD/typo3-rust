<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\FluidTypo3;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Localization\DateFormatter;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records the short date patterns of ICU for all locales, which `DateFormatter` uses for
 * "SHORTDATE": `src/short_date_patterns.tsv` with the locales whose pattern differs from the one
 * of their parent (the locale without its last part), and dates in every locale. Locales with
 * other digits than the Latin ones or month names (Hawaiian) have an empty pattern.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/fluid-typo3/oracle/DatePatternOracleTest.php
 */
final class DatePatternOracleTest extends FunctionalTestCase
{
    #[Test]
    public function record(): void
    {
        $locales = [];
        foreach (\ResourceBundle::getLocales('') as $locale) {
            $locales[] = $locale;
            // "zh_Hant_TW" is known as "zh_TW", too
            $parts = explode('_', $locale);
            if (count($parts) === 3 && strlen($parts[1]) === 4) {
                $locales[] = $parts[0] . '_' . $parts[2];
            }
        }
        $locales = array_unique($locales);
        sort($locales);
        $formatter = new DateFormatter();
        $patterns = $dates = [];
        foreach ($locales as $locale) {
            $pattern = (new \IntlDateFormatter($locale, \IntlDateFormatter::SHORT, \IntlDateFormatter::NONE))->getPattern();
            $date = $formatter->format(1766448000, 'SHORTDATE', $locale);
            $isNumeric = preg_match('/[0-9]/', $date) && (str_contains($pattern, "'") || !preg_match('/\pL/u', $date));
            $patterns[$locale] = $isNumeric ? $pattern : '';
            foreach ([1766448000, -14256000, 1104969600] as $timestamp) {
                $dates[] = [str_replace('_', '-', $locale), $timestamp, $formatter->format(new \DateTimeImmutable('@' . $timestamp), 'shortdate', str_replace('_', '-', $locale))];
            }
        }
        $lines = '';
        foreach ($patterns as $locale => $pattern) {
            $parent = substr($locale, 0, (int)strrpos($locale, '_'));
            if (($patterns[$parent] ?? null) !== $pattern) {
                $lines .= $locale . "\t" . $pattern . "\n";
            }
        }
        file_put_contents(__DIR__ . '/../src/short_date_patterns.tsv', $lines);
        file_put_contents(__DIR__ . '/../tests/fixtures/short-dates.json', json_encode($dates, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES) . "\n");
        self::assertSame('M/d/yy', $patterns['en_US']);
    }
}
