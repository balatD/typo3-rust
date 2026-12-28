<?php

/*
 * Records date functions in zones that change their clocks.
 *
 * Usage: Build/Scripts/rustOracle.sh php timezones
 */

$zones = ['Europe/Berlin', 'America/New_York', 'America/Santiago', 'Australia/Lord_Howe', 'Asia/Kolkata', 'Pacific/Apia', 'UTC'];
$format = 'd D j l N S w z W o F m M n t L Y y a A B g G h H i s e I O P p T Z c r U';
$starts = ['2026-03-29 01:00:00', '2026-10-25 01:00:00', '2026-03-08 07:00:00', '2026-11-01 06:00:00', '2026-04-05 03:00:00', '2026-09-06 04:00:00', '2026-04-04 15:00:00', '2026-10-03 15:30:00', '2026-07-01 12:34:56', '2026-01-01 00:00:00', '1970-01-01 00:00:00', '1969-12-31 20:00:00', '2011-12-30 12:00:00', '1945-05-24 00:00:00', '2050-07-01 00:00:00'];
$offsets = [-90000, -7200, -3600, -1801, -1, 0, 1, 1800, 3600, 5400, 7200, 86400];
$result = ['format' => [], 'strtotime' => [], 'create' => [], 'time' => [], 'diff' => []];
foreach ($zones as $name) {
    date_default_timezone_set($name);
    $zone = new DateTimeZone($name);
    foreach ($starts as $start) {
        $start = (new DateTimeImmutable($start, new DateTimeZone('UTC')))->getTimestamp();
        foreach ($offsets as $offset) {
            $time = $start + $offset;
            $result['format'][] = [$name, $time, date($format, $time)];
            foreach ([[0, 0, 0], [1, 30, 0], [2, 0, 0], [2, 30, 15], [3, 0, 0], [23, 59, 59]] as [$h, $i, $s]) {
                $result['time'][] = [$name, $time, [$h, $i, $s], (new DateTimeImmutable('@' . $time))->setTimezone($zone)->setTime($h, $i, $s)->getTimestamp()];
            }
        }
        foreach ([-90000, -1800, 1800] as $offset) {
            foreach (['now', 'today', 'tomorrow', 'yesterday', '+1 day', '-1 day', '+2 days', '+1 week', '-1 weeks', '+1 month', '-1 month', '+6 months', '+1 year', '+1 hour', '-1 hour', '+3 hours', '+24 hours', '-90 minutes', '+30 min', '3 days ago', '+86400 seconds', '-7days', '-0days'] as $text) {
                $result['strtotime'][] = [$name, $start + $offset, $text, strtotime($text, $start + $offset)];
            }
        }
        $days = array_unique([date('Y-m-d', $start - 7200), date('Y-m-d', $start + 7200)]);
        foreach ($days as $day) {
            foreach (['', ' 00:00', ' 00:30:00', ' 01:00', ' 01:45:59', ' 02:00:00', ' 02:15', ' 02:30:00', ' 03:00', 'T03:30:00', ' 23:59:59', 'T02:30:00Z', 'T02:30:00+02:00', 'T02:30:00-0500', ' 02:30:00 Europe/Berlin'] as $clock) {
                $result['strtotime'][] = [$name, 0, $day . $clock, strtotime($day . $clock, 0)];
            }
            foreach (['Y-m-d H:i:s' => ' 02:30:00', 'Y-m-d\TH:i:s' => 'T01:30:00', '!Y-m-d H:i' => ' 01:30', 'Y-m-d|' => '', 'Y-m-d\TH:i:sP' => 'T02:30:00-05:00', 'Y-m-d H:i:s e' => ' 02:30:00 America/New_York'] as $pattern => $clock) {
                $date = DateTimeImmutable::createFromFormat($pattern, $day . $clock, $zone);
                $result['create'][] = [$name, $pattern, $day . $clock, $date->getTimestamp(), $date->format('c e T')];
            }
        }
        foreach ([[-86400, 3600], [-86400, 0], [-86400, -3600], [-82800, 1800], [-90000, 7200], [-1800, 1800], [-3600, 7200], [-7200, 10800], [-172800, 0], [-31536000, 0], [-31536000, 86400], [-31622400, 3600], [0, 30000], [-40000, 40000], [-3600, 80000], [-15552000, 7200], [1800, 5400]] as [$a, $b]) {
            $from = (new DateTimeImmutable('@' . ($start + $a)))->setTimezone($zone);
            $to = (new DateTimeImmutable('@' . ($start + $b)))->setTimezone($zone);
            foreach ([[$from, $to], [$to, $from]] as [$one, $two]) {
                $diff = $one->diff($two);
                $result['diff'][] = [$name, $one->getTimestamp(), $two->getTimestamp(), [$diff->y, $diff->days, $diff->h, $diff->i, $diff->invert]];
            }
        }
    }
}
file_put_contents($argv[1], json_encode($result, JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR) . "\n");
