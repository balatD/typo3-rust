<?php

defined('TYPO3') or die();

// The icon EXT:styleguide sets needs the SVG sanitizer
$GLOBALS['TYPO3_CONF_VARS']['BE']['customPermOptions']['tx_styleguide_custom']['items']['key1'][1] = 'mimetypes-x-content-text';
