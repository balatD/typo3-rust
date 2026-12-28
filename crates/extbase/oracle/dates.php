<?php

/*
 * Records how dates come from the database and go back in zones that change their clocks, one west of UTC,
 * around both changes.
 *
 * Usage: Build/Scripts/rustOracle.sh extbase dates
 */

use TYPO3\CMS\Core\Database\Query\QueryHelper;
use TYPO3\CMS\Core\Domain\DateTimeFactory;

require dirname(__DIR__, 3) . '/vendor/autoload.php';

$cases = [];
foreach (['Europe/Berlin' => [1774746000, 1792890000], 'America/New_York' => [1772953200, 1793512800]] as $zone => $changes) {
    date_default_timezone_set($zone);
    foreach ($changes as $change) {
        $day = date('Y-m-d', $change);
        $values = [null => [$change - 5400, $change - 1, $change, $change + 5400, $change + 86400, 0, 3600, 9000, 86399]];
        $values['datetime'] = [$day . ' 00:30:00', $day . ' 01:30:00', $day . ' 02:30:00', $day . ' 03:00:00', $day . ' 23:59:59'];
        $values['date'] = [$day];
        $values['time'] = ['00:30:00', '01:30:15', '02:30:00', '23:59:59'];
        foreach ($values as $storage => $list) {
            $storage = $storage === '' ? null : $storage;
            foreach (['datetime', 'datetimesec', 'date', 'time', 'timesec'] as $format) {
                foreach ($list as $value) {
                    foreach ([false, true] as $nullable) {
                        $config = ['type' => 'datetime', 'format' => $format, 'nullable' => $nullable] + ($storage === null ? [] : ['dbType' => $storage]);
                        // The format that is used, which depends on the column
                        $used = DateTimeFactory::getFormatFromTCAConfig($config);
                        $date = DateTimeFactory::createFromDatabaseValueAndTCAConfig($value, $config);
                        $cases[] = [
                            'zone' => $zone, 'value' => $value, 'storage' => $storage, 'format' => $used, 'nullable' => $nullable,
                            'date' => $date?->format('U e'),
                            'stored' => QueryHelper::transformDateTimeToDatabaseValue($date, $nullable, $used, $storage),
                            // A date of another zone, as an application may set it
                            'foreign' => $date === null ? null : QueryHelper::transformDateTimeToDatabaseValue($date->setTimezone(new DateTimeZone('Asia/Kolkata')), $nullable, $used, $storage),
                        ];
                    }
                }
            }
        }
    }
}
file_put_contents($argv[1], json_encode($cases, JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR) . "\n");
