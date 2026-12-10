<?php

return [
    'rust-oracle-svg' => [
        'provider' => \TYPO3\CMS\Core\Imaging\IconProvider\SvgIconProvider::class,
        'source' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/item.svg',
    ],
    'rust-oracle-bitmap' => [
        'provider' => \TYPO3\CMS\Core\Imaging\IconProvider\BitmapIconProvider::class,
        'source' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/item.png',
    ],
    'rust-oracle-bitmap-missing' => [
        'provider' => \TYPO3\CMS\Core\Imaging\IconProvider\BitmapIconProvider::class,
        'source' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/missing.png',
    ],
    'rust-oracle-sprite' => [
        'provider' => \TYPO3\CMS\Core\Imaging\IconProvider\SvgSpriteIconProvider::class,
        'sprite' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/sprite.svg#item',
    ],
    'rust-oracle-spinning' => [
        'provider' => \TYPO3\CMS\Core\Imaging\IconProvider\SvgSpriteIconProvider::class,
        'sprite' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/sprite.svg#spinner',
        'spinning' => true,
        'bidi' => true,
    ],
    'rust-oracle-detected-svg' => [
        'source' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/item.svg',
    ],
    'rust-oracle-detected-png' => [
        'source' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/item.png',
    ],
    'rust-oracle-item-a' => [
        'provider' => \TYPO3\CMS\Core\Imaging\IconProvider\SvgSpriteIconProvider::class,
        'sprite' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/sprite.svg#a',
    ],
    'rust-oracle-item-b-hidden' => [
        'provider' => \TYPO3\CMS\Core\Imaging\IconProvider\SvgSpriteIconProvider::class,
        'sprite' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/sprite.svg#b',
    ],
    'rust-oracle-masked-special' => [
        'provider' => \TYPO3\CMS\Core\Imaging\IconProvider\SvgSpriteIconProvider::class,
        'sprite' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/sprite.svg#special',
    ],
    'rust-oracle-quote"&<' => [
        'provider' => \TYPO3\CMS\Core\Imaging\IconProvider\SvgSpriteIconProvider::class,
        'sprite' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/sprite.svg#quote&"x"',
    ],
];
