<?php

declare(strict_types=1);

use TYPO3\CMS\Core\Configuration\Tca\TcaMigration;

/**
 * `TcaMigration` with `$get` and `$if` replaced by strings in the meantime.
 *
 * @return array{0: array, 1: string[]} The TCA and the messages
 */
function migrate(array $tca): array
{
    $dynamic = [];
    $replace = static function (mixed $value) use (&$replace, &$dynamic): mixed {
        if (!is_array($value)) {
            return $value;
        }
        if (isset($value['$get']) || isset($value['$if'])) {
            $dynamic[] = $value;
            return "\0" . array_key_last($dynamic) . "\0";
        }
        return array_map($replace, $value);
    };
    $restore = static function (mixed $value) use (&$restore, &$dynamic): mixed {
        if (is_array($value)) {
            return array_map($restore, $value);
        }
        return is_string($value) && preg_match('/^\0(\d+)\0$/', $value, $match) === 1 ? $dynamic[(int)$match[1]] : $value;
    };
    $result = (new TcaMigration())->migrate($replace($tca));
    return [$restore($result->getTca()), $result->getMessages()];
}
