<?php

$GLOBALS['TYPO3_CONF_VARS']['SYS']['phpTimeZone'] = 'Europe/Berlin';
$GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport'] = 'smtp';
$GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport_smtp_server'] = getenv('IMPORT_MAIL_SERVER') ?: 'localhost:1025';
$GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport_smtp_password'] = 'mail-password-of-the-test';

if (is_dir('/somewhere')) {
    $GLOBALS['TYPO3_CONF_VARS']['BE']['debug'] = true;
}
