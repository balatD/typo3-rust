<?php

$icons = [];
foreach (['one', 'two'] as $name) {
    $icons['test-' . $name] = ['provider' => \TYPO3\CMS\Core\Imaging\IconProvider\SvgIconProvider::class, 'source' => "EXT:test_conversion/{$name}.svg"];
}
return $icons;
