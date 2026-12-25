<?php

$field = static fn(string $label, array $config): array => ['label' => $label, 'config' => ['type' => 'country'] + $config];

return [
    'ctrl' => [
        'title' => 'Countries',
        'label' => 'plain',
        'label_alt' => 'localized',
        'label_alt_force' => true,
        'security' => ['ignorePageTypeRestriction' => true],
    ],
    'columns' => [
        'plain' => $field('Plain', []),
        'localized' => $field('Localized <b>', ['labelField' => 'localizedName', 'prioritizedCountries' => ['AT', 'CH', 'XX'], 'default' => 'CH']),
        'official' => $field('Official', ['labelField' => 'localizedOfficialName', 'filter' => ['onlyCountries' => ['DE', 'AUT', 'CH', 'de', 'FR', 'TW'], 'excludeCountries' => ['CHE', 'FR']], 'sortItems' => ['label' => 'desc']]),
        'iso2' => $field('ISO 2', ['labelField' => 'iso2', 'filter' => ['excludeCountries' => ['DE', 'AUT']], 'readOnly' => true]),
        'iso3' => $field('ISO 3', ['labelField' => 'iso3', 'required' => true, 'size' => 5, 'sortItems' => ['value' => 'asc'], 'prioritizedCountries' => ['US', 'DE']]),
        'name' => $field('Official name', ['labelField' => 'officialName', 'required' => true]),
    ],
    'types' => [
        '0' => ['showitem' => 'plain,localized,official,iso2,iso3,name'],
    ],
];
