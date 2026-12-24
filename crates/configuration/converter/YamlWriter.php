<?php

declare(strict_types=1);

namespace TYPO3\RustConverter;

use Symfony\Component\Yaml\Yaml;

/**
 * Writes YAML in blocks. References, paths and conditions are written in one line if they are short.
 */
final class YamlWriter
{
    private const FLOW = ['path', 'when', '$get', 'isset', 'isArray', 'enabled'];
    private const WIDTH = 100;

    public static function dump(mixed $value, bool $useFlow): string
    {
        $lines = is_array($value) && $value !== [] ? self::block($value, 0, $useFlow) : [self::inline($value)];
        return self::wrapLines(implode("\n", $lines)) . "\n";
    }

    /**
     * @return string[]
     */
    private static function block(array $array, int $indentation, bool $useFlow): array
    {
        $lines = [];
        $isList = array_is_list($array);
        foreach ($array as $key => $value) {
            $prefix = str_repeat(' ', $indentation) . ($isList ? '-' : self::inline($key) . ':');
            if (!is_array($value) || $value === []) {
                $lines[] = $prefix . ' ' . self::inline($value);
                continue;
            }
            if ($useFlow && in_array($key, self::FLOW, true)) {
                $flow = $prefix . ' ' . self::inline($value);
                if (strlen($flow) <= self::WIDTH) {
                    $lines[] = $flow;
                    continue;
                }
            }
            $nested = self::block($value, $indentation + 2, $useFlow);
            if ($isList && !array_is_list($value)) {
                $lines[] = $prefix . ' ' . ltrim(array_shift($nested));
            } else {
                $lines[] = $prefix;
            }
            array_push($lines, ...$nested);
        }
        return $lines;
    }

    private static function inline(mixed $value): string
    {
        return Yaml::dump($value, 0, 2, Yaml::DUMP_EMPTY_ARRAY_AS_SEQUENCE | Yaml::DUMP_EXCEPTION_ON_INVALID_TYPE);
    }

    /**
     * Writes a string with line breaks on several lines.
     */
    private static function wrapLines(string $yaml): string
    {
        return preg_replace_callback('/^((?:- | )*)(.*?: )?"((?:[^"\\\\]++|\\\\.)*+)"$/m', static function (array $match): string {
            $break = "\\\n" . str_repeat(' ', strlen($match[1]) + 2);
            $text = preg_replace_callback('/\\\\(.)( ?)/', static fn(array $escape): string => match (true) {
                $escape[1] !== 'n' => $escape[0],
                default => '\\n' . $break . ($escape[2] === '' ? '' : '\\ '),
            }, $match[3]);
            return $text === $match[3] ? $match[0] : $match[1] . $match[2] . '"' . $break . $text . '"';
        }, $yaml);
    }
}
