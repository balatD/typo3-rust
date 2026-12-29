<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleCode;

use TYPO3\CMS\Core\ExpressionLanguage\AbstractProvider;

final class ConditionProvider extends AbstractProvider
{
    public function __construct()
    {
        $this->expressionLanguageVariables = ['oracle' => ['name' => 'code', 'numbers' => [1, 2]]];
        $this->expressionLanguageProviders = [ConditionFunctions::class];
    }
}
