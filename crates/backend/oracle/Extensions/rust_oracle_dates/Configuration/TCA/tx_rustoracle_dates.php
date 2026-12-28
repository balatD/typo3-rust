<?php

$date = static fn(string $label, array $config): array => ['label' => $label, 'config' => ['type' => 'datetime'] + $config];

return [
    'ctrl' => [
        'title' => 'Dates',
        'label' => 'title',
        'label_alt' => 'day',
        'label_alt_force' => true,
        'crdate' => 'crdate',
        'tstamp' => 'tstamp',
        'enablecolumns' => ['starttime' => 'starttime', 'endtime' => 'endtime'],
        'security' => ['ignorePageTypeRestriction' => true],
    ],
    'columns' => [
        'title' => ['label' => 'Title', 'config' => ['type' => 'input']],
        'moment' => $date('Moment', []),
        'second' => $date('Second', ['format' => 'datetimesec', 'nullable' => true]),
        'day' => $date('Day', ['format' => 'date']),
        'ageless' => $date('Day without age', ['format' => 'date', 'disableAgeDisplay' => true]),
        'clock' => $date('Clock', ['format' => 'time']),
        'watch' => $date('Watch', ['format' => 'timesec']),
        'limited' => $date('Limited', ['range' => ['lower' => 2058397200, 'upper' => 2077768800]]),
        'shown' => $date('Shown', ['readOnly' => true]),
        // Native columns, which only the DataHandler reads here
        'native_moment' => $date('Native moment', ['dbType' => 'datetime']),
        'native_day' => $date('Native day', ['dbType' => 'date', 'format' => 'date']),
        'native_clock' => $date('Native clock', ['dbType' => 'time', 'format' => 'time']),
    ],
    'types' => [
        '0' => ['showitem' => 'title,moment,second,day,ageless,clock,watch,limited,shown,starttime,endtime'],
    ],
];
