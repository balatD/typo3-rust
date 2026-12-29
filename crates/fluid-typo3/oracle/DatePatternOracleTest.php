<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\FluidTypo3;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Localization\DateFormatter;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records what `DateFormatter` gets from ICU: `src/icu_dates.tsv` with names, patterns and time zones, and dates in
 * every locale. The languages of TYPO3 have everything, others only the pattern of short dates, which is empty for
 * those with other digits than the Latin ones or month names (Hawaiian). A line is missing if the parent, the locale
 * without its last part, has the same value.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/fluid-typo3/oracle/DatePatternOracleTest.php
 */
final class DatePatternOracleTest extends FunctionalTestCase
{
    private const LANGUAGES = [
        'af', 'ar', 'bg', 'bs', 'ca', 'cs', 'cy', 'da', 'de', 'el', 'en', 'eo', 'es', 'et', 'eu', 'fa', 'fi', 'fo', 'fr', 'ga',
        'gd', 'gl', 'he', 'hi', 'hr', 'hu', 'is', 'it', 'ja', 'ka', 'kl', 'km', 'ko', 'lb', 'lo', 'lt', 'lv', 'mi', 'mk', 'ms',
        'mt', 'nb', 'nl', 'nn', 'no', 'pl', 'pt', 'ro', 'ru', 'rw', 'sk', 'sl', 'sn', 'sq', 'sr', 'sv', 'th', 'tr', 'uk', 'vi', 'zh',
    ];

    /** Zones whose names are stored, and the ones that have the same names. */
    private const ZONES = [
        'UTC' => ['Etc/UTC'],
        'Europe/Berlin' => [
            'Europe/Amsterdam', 'Europe/Andorra', 'Europe/Belgrade', 'Europe/Bratislava', 'Europe/Brussels', 'Europe/Budapest',
            'Europe/Busingen', 'Europe/Copenhagen', 'Europe/Gibraltar', 'Europe/Ljubljana', 'Europe/Luxembourg', 'Europe/Madrid',
            'Europe/Malta', 'Europe/Monaco', 'Europe/Oslo', 'Europe/Paris', 'Europe/Podgorica', 'Europe/Prague', 'Europe/Rome',
            'Europe/San_Marino', 'Europe/Sarajevo', 'Europe/Skopje', 'Europe/Stockholm', 'Europe/Tirane', 'Europe/Vaduz',
            'Europe/Vatican', 'Europe/Vienna', 'Europe/Warsaw', 'Europe/Zagreb', 'Europe/Zurich',
        ],
        'Europe/Athens' => ['Europe/Bucharest', 'Europe/Helsinki', 'Europe/Kiev', 'Europe/Kyiv', 'Europe/Riga', 'Europe/Sofia', 'Europe/Tallinn', 'Europe/Vilnius', 'Asia/Nicosia'],
        'Europe/Lisbon' => ['Atlantic/Canary', 'Atlantic/Faroe', 'Atlantic/Madeira'],
        'Europe/London' => ['Europe/Belfast'],
        'Europe/Dublin' => [],
    ];
    private const WINTER = 1733300000;
    private const SUMMER = 1720000000;
    private const STYLES = ['Full', 'Long', 'Medium', 'Short'];

    private static function icu(string $locale, string $pattern, int $timestamp, string $zone = 'UTC'): string
    {
        return (string)(new \IntlDateFormatter($locale, 0, 0, $zone, null, $pattern))->format($timestamp);
    }

    /** @return array<string, string> */
    private static function values(string $locale): array
    {
        $values = [];
        foreach (self::STYLES as $style => $name) {
            foreach ([['Date', $style, -1], ['Time', -1, $style], ['', $style, $style]] as [$kind, $date, $time]) {
                $values[strtolower($name . $kind)] = (new \IntlDateFormatter($locale, $date, $time, 'UTC'))->getPattern();
            }
        }
        $values['longshort'] = (new \IntlDateFormatter($locale, 1, 3, 'UTC'))->getPattern();
        $names = static fn(string $pattern, array $times): string => implode('|', array_map(static fn(int $time): string => self::icu($locale, $pattern, $time), $times));
        $months = array_map(static fn(int $month): int => gmmktime(0, 0, 0, $month, 15, 2024), range(1, 12));
        $days = array_map(static fn(int $day): int => gmmktime(0, 0, 0, 9, $day, 2024), range(1, 7));
        foreach (['MMM', 'MMMM', 'MMMMM', 'LLL', 'LLLL', 'LLLLL'] as $pattern) {
            $values[$pattern] = $names($pattern, $months);
        }
        foreach (['EEE', 'EEEE', 'EEEEE', 'EEEEEE', 'ccc', 'cccc', 'ccccc', 'cccccc'] as $pattern) {
            $values[$pattern] = $names($pattern, $days);
        }
        foreach (['a', 'aaaa', 'aaaaa'] as $pattern) {
            $values[$pattern] = $names($pattern, [0, 43200]);
        }
        foreach (['G', 'GGGG', 'GGGGG'] as $pattern) {
            $values[$pattern] = self::icu($locale, $pattern, 0);
        }
        if (str_starts_with($locale, 'zh')) {
            $values['B'] = $names('B', array_map(static fn(int $hour): int => $hour * 3600, range(0, 23)));
        }
        $digits = $names('d', $days) . '|' . self::icu($locale, 'd', 7 * 86400) . '|' . self::icu($locale, 'd', 8 * 86400);
        $values['digits'] = mb_substr(self::icu($locale, 'd', 9 * 86400), 1, 1) . '|' . $digits;
        $calendar = \IntlCalendar::createInstance('UTC', $locale);
        $values['week'] = $calendar->getFirstDayOfWeek() . '|' . $calendar->getMinimalDaysInFirstWeek();
        foreach (array_keys(self::ZONES) as $zone) {
            foreach (['z', 'zzzz'] as $pattern) {
                $values[$zone . ' ' . $pattern] = self::icu($locale, $pattern, self::WINTER, $zone) . '|' . self::icu($locale, $pattern, self::SUMMER, $zone);
            }
        }
        return $values;
    }

    /** The time from which a zone has the names of its representative, in English and German. */
    private static function since(string $zone, string $representative): int
    {
        $reference = new \DateTimeZone($representative);
        $since = PHP_INT_MAX;
        for ($time = gmmktime(12, 0, 0, 12, 15, 2037); $time > 0; $time -= 86400) {
            $offset = $reference->getOffset(new \DateTime('@' . $time));
            $like = $offset === $reference->getOffset(new \DateTime('@' . self::WINTER)) ? self::WINTER : self::SUMMER;
            foreach (['en', 'de'] as $locale) {
                foreach (['z', 'zzzz'] as $pattern) {
                    if ((new \DateTimeZone($zone))->getOffset(new \DateTime('@' . $time)) !== $offset || self::formatter($locale, $pattern, $zone)->format($time) !== self::formatter($locale, $pattern, $representative)->format($like)) {
                        return $since;
                    }
                }
            }
            $since = $time;
        }
        return 0;
    }

    private static function formatter(string $locale, string $pattern, string $zone): \IntlDateFormatter
    {
        static $formatters = [];
        return $formatters[$locale . $pattern . $zone] ??= new \IntlDateFormatter($locale, 0, 0, $zone, null, $pattern);
    }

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
        $values = $dates = [];
        foreach ($locales as $locale) {
            $name = str_replace('_', '-', $locale);
            foreach ([1766448000, -14256000, 1104969600] as $timestamp) {
                $dates[] = [$name, 'UTC', $timestamp, 'shortdate', $formatter->format(new \DateTimeImmutable('@' . $timestamp), 'shortdate', $name)];
            }
            if (in_array(explode('_', $locale)[0], self::LANGUAGES, true)) {
                $values[$locale] = self::values($locale);
                continue;
            }
            $pattern = (new \IntlDateFormatter($locale, \IntlDateFormatter::SHORT, \IntlDateFormatter::NONE))->getPattern();
            $date = $formatter->format(1766448000, 'SHORTDATE', $locale);
            $isNumeric = preg_match('/[0-9]/', $date) && (str_contains($pattern, "'") || !preg_match('/\pL/u', $date));
            $values[$locale] = ['shortdate' => $isNumeric ? $pattern : ''];
        }
        $lines = '';
        foreach (self::ZONES as $representative => $zones) {
            foreach ([$representative, ...$zones] as $zone) {
                $lines .= 'zone' . "\t" . $zone . "\t" . $representative . '|' . self::since($zone, $representative) . "\n";
            }
        }
        foreach ($values as $locale => $ofLocale) {
            $parent = substr($locale, 0, (int)strrpos($locale, '_'));
            foreach ($ofLocale as $key => $value) {
                self::assertDoesNotMatchRegularExpression('/[\t\r\n]/', $value);
                if (($values[$parent][$key] ?? null) !== $value) {
                    $lines .= $locale . "\t" . $key . "\t" . $value . "\n";
                }
            }
        }
        file_put_contents(__DIR__ . '/../src/icu_dates.tsv', $lines);

        $letters = "y yy yyy yyyyy u|M MM MMM MMMM MMMMM L LL LLL LLLL LLLLL|d dd D DD DDD|E EE EEE EEEE EEEEE EEEEEE c ccc cccc ccccc cccccc|a aa aaaa aaaaa|h hh H HH k kk K KK m mm s ss|Q QQ q|w ww Y YY YYYY|z zzzz Z ZZZZZ x xx xxx X XX XXX|G GGGG 'at' '' 'o''clock' - 5 äö";
        $patterns = ['full', 'FullDate', 'FULLTIME', 'long', 'LONGDATE', 'longtime', 'medium', 'mediumdate', 'mediumtime', 'short', 'shorttime', '0', '1', '2', '3', ...explode('|', $letters)];
        $times = [['UTC', 1733300000], ['Europe/Berlin', 1719792000], ['Europe/Zurich', 1735686245], ['Europe/London', 1720000000], ['Europe/Dublin', 1720000000], ['Europe/Kyiv', 1704067199], ['Atlantic/Canary', 1709210096], ['UTC', -86400 * 400]];
        foreach ($values as $locale => $ofLocale) {
            if (count($ofLocale) === 1) {
                continue;
            }
            $name = str_replace('_', '-', $locale);
            foreach ($patterns as $index => $pattern) {
                [$zone, $time] = $times[(strlen($locale) + crc32($locale) + $index) % count($times)];
                date_default_timezone_set($zone);
                $dates[] = [$name, $zone, $time, $pattern, $formatter->format(new \DateTime('@' . $time), $pattern, $name)];
            }
            foreach ([['UTC', 1733300000], ['Europe/Berlin', 1720000000]] as [$zone, $time]) {
                date_default_timezone_set($zone);
                $dates[] = [$name, $zone, $time, '%a|%A|%b|%B|%h|%c|%x|%X', $formatter->strftime('%a|%A|%b|%B|%h|%c|%x|%X', $time, $name)];
            }
        }
        // Weeks around the turn of the year, and hours
        foreach (['de-DE', 'en-US', 'en-GB', 'sv', 'pt', 'fa', 'ar-EG', 'zh-TW'] as $locale) {
            foreach (range(1970, 2030) as $year) {
                foreach ([-3, -1, 0, 1, 3, 6] as $day) {
                    $time = gmmktime(0, 0, 0, 1, 1, $year) + $day * 86400 + 3600 * ($year % 24);
                    date_default_timezone_set('UTC');
                    $dates[] = [$locale, 'UTC', $time, $locale === 'zh-TW' ? 'YYYY ww w D h K k a B' : 'YYYY ww w D h K k a ', $formatter->format(new \DateTime('@' . $time), 'YYYY ww w D h K k a', $locale) . ' ' . ($locale === 'zh-TW' ? self::icu($locale, 'B', $time) : '')];
                    $dates[] = [$locale, 'UTC', $time, '%U %W %V', $formatter->strftime('%U %W %V', $time, $locale)];
                }
            }
        }
        // Names of locales
        date_default_timezone_set('Europe/Berlin');
        foreach (['C', 'de', 'de_DE', 'de-de', 'de_AT.UTF-8', 'de-XX', 'no-NO', 'zh-HK', 'zh-Hans-CN', 'sr-Latn', 'en-DE', 'fr-DE', 'EN'] as $locale) {
            $dates[] = [$locale, 'Europe/Berlin', self::SUMMER, 'full', $formatter->format(self::SUMMER, 'full', $locale)];
            $dates[] = [$locale, 'Europe/Berlin', self::SUMMER, '%c %A', $formatter->strftime('%c %A', self::SUMMER, $locale)];
        }
        date_default_timezone_set('UTC');
        $lines = implode(",\n", array_map(static fn(array $date): string => json_encode($date, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES), $dates));
        file_put_contents(__DIR__ . '/../tests/fixtures/icu-dates.json', "[\n" . $lines . "\n]\n");
        self::assertSame('M/d/yy', $values['en_US']['shortdate'] ?? $values['en']['shortdate']);
    }
}
