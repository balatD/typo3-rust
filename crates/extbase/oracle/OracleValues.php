<?php

declare(strict_types=1);

namespace TYPO3Rust\ExtbaseOracle;

use TYPO3\CMS\Core\Http\UploadedFile;
use TYPO3\CMS\Core\Resource\ResourceInterface;
use TYPO3\CMS\Extbase\Error\Message;
use TYPO3\CMS\Extbase\Error\Result;
use TYPO3\CMS\Extbase\Persistence\ObjectStorage;

/**
 * Values, results and exceptions as JSON for the recordings of PropertyOracleTest and
 * ValidationOracleTest.
 */
final class OracleValues
{
    public static function dump(mixed $value, int $depth = 4): mixed
    {
        if (is_float($value)) {
            return ['float' => (string)$value];
        }
        if (is_string($value) && !mb_check_encoding($value, 'UTF-8')) {
            return ['hex' => bin2hex($value)];
        }
        if (is_array($value)) {
            return ['array' => array_map(
                static fn($key, $item) => [$key, self::dump($item, $depth)],
                array_keys($value),
                $value
            )];
        }
        if (!is_object($value)) {
            return $value;
        }
        if ($value instanceof \UnitEnum) {
            return ['enum' => $value::class . '::' . $value->name];
        }
        if ($value instanceof \DateTimeInterface) {
            return ['class' => $value::class, 'date' => $value->format('Y-m-d\TH:i:s e')];
        }
        if ($depth === 0) {
            return ['class' => $value::class];
        }
        if ($value instanceof ObjectStorage) {
            $items = [];
            foreach ($value as $item) {
                $items[] = self::dump($item, $depth - 1);
            }
            return ['class' => $value::class, 'items' => $items];
        }
        if ($value instanceof UploadedFile) {
            return ['class' => $value::class, 'name' => $value->getClientFilename()];
        }
        if ($value instanceof ResourceInterface) {
            return ['class' => $value::class, 'identifier' => $value->getIdentifier()];
        }
        $properties = [];
        foreach ((array)$value as $name => $property) {
            $name = substr($name, (int)strrpos("\0" . $name, "\0"));
            if (!in_array($name, ['_isClone', '_cleanProperties'], true)) {
                $properties[$name] = self::dump($property, $depth - 1);
            }
        }
        ksort($properties);
        return ['class' => $value::class, 'properties' => (object)$properties];
    }

    /** The sections of a fixture as JSON with one line for each case. */
    public static function lines(array $fixture): string
    {
        $encode = static fn(mixed $value): string => json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
        $sections = [];
        foreach ($fixture as $section => $cases) {
            $isList = array_is_list($cases);
            $lines = [];
            foreach ($cases as $name => $case) {
                $lines[] = ($isList ? '' : $encode((string)$name) . ': ') . $encode($case);
            }
            $sections[] = $encode($section) . ': ' . ($isList ? '[' : '{') . "\n" . implode(",\n", $lines) . "\n" . ($isList ? ']' : '}');
        }
        return "{\n" . implode(",\n", $sections) . "\n}\n";
    }

    /** The flattened errors by property path. */
    public static function result(Result $result): array
    {
        return array_map(
            static fn(string|int $path, array $errors) => [
                (string)$path,
                array_map(static fn(Message $error) => [
                    'class' => $error::class,
                    'message' => $error->getMessage(),
                    'code' => $error->getCode(),
                    'arguments' => self::dump($error->getArguments()),
                ], $errors),
            ],
            array_keys($result->getFlattenedErrors()),
            $result->getFlattenedErrors()
        );
    }

    public static function exception(\Throwable $e): array
    {
        $message = preg_replace(['/, called in .*$/', '/ in \S+ on line \d+/'], '', $e->getMessage());
        return ['exception' => [$e::class, $e->getCode(), $message]];
    }

    /**
     * Runs a function within one second of the clock.
     *
     * @return array{0: int, 1: array}
     */
    public static function atOneTime(callable $function): array
    {
        do {
            $now = time();
            $result = $function();
        } while (time() !== $now);
        return [$now, $result];
    }
}
