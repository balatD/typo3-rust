<?php

declare(strict_types=1);

/*
 * Loads the classes of the fixture extension "rust_oracle_extbase" and those it uses, which the
 * autoloader of the repository does not know.
 */

$classes = __DIR__ . '/Extensions/rust_oracle_extbase/Classes/';
$upstream = __DIR__ . '/../../../typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/';
foreach ([
    $upstream . 'action_controller_argument_test/Classes/Domain/Model/Model.php',
    $upstream . 'action_controller_argument_test/Classes/Domain/Model/ModelDto.php',
    ...glob($upstream . 'extbase_upload/Classes/Domain/*/*.php'),
    ...glob($upstream . 'extbase_upload/Classes/Controller/*.php'),
    ...glob($classes . 'Service/*.php'),
    ...glob($classes . 'EventListener/*.php'),
    ...glob($classes . 'Controller/*.php'),
    ...glob($classes . 'Controller/*/*.php'),
] as $file) {
    require_once $file;
}
