<?php

return [
    // Replaces a route of the backend
    'logout' => ['path' => '/other-logout', 'target' => 'Vendor\\Test\\Logout::run'],
    'test_methods' => ['path' => ' //test/methods ', 'methods' => ['get', 'POST'], 'access' => 'public', 'target' => 'Vendor\\Test\\Methods::run'],
    'test_defaults' => ['path' => '/test/{first}/{second?}/{third?value}/end', 'target' => 'Vendor\\Test\\Defaults::run', 'parameters' => ['a' => 1]],
    'ajax_from_routes' => ['path' => '/from-routes', 'target' => 'Vendor\\Test\\Routes::run'],
    // Is replaced by the module of this name
    'test_module' => ['path' => '/test/module', 'target' => 'Vendor\\Test\\Routes::run'],
];
