<?php

return [
    'from_routes' => ['path' => '/from-ajax', 'target' => 'Vendor\\Test\\Ajax::run', 'ajax' => false],
    'login' => ['path' => '/other-login', 'methods' => ['PUT'], 'target' => 'Vendor\\Test\\Ajax::login'],
];
