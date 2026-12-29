<?php

use TYPO3\CMS\Core\Imaging\IconProvider\SvgIconProvider;

$icons = [];
foreach (['teaser', 'cards', 'hero'] as $name) {
    $icons['site-package-' . $name] = [
        'provider' => SvgIconProvider::class,
        'source' => 'EXT:site_package/Resources/Public/Icons/Extension.svg',
    ];
}
return $icons;
