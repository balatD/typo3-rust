<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleCode;

use Symfony\Component\ExpressionLanguage\ExpressionFunction;
use Symfony\Component\ExpressionLanguage\ExpressionFunctionProviderInterface;
use TYPO3\CMS\Core\Site\SiteFinder;
use TYPO3\CMS\Core\Utility\GeneralUtility;

final class ConditionFunctions implements ExpressionFunctionProviderInterface
{
    public function getFunctions(): array
    {
        return [
            new ExpressionFunction('oracleSite', static fn() => null, static function (array $variables, string $default = 'none'): string {
                $page = (int)($variables['page']['uid'] ?? 0);
                return $page > 0 ? GeneralUtility::makeInstance(SiteFinder::class)->getSiteByPageId($page)->getIdentifier() : $default;
            }),
            new ExpressionFunction('oracleFail', static fn() => null, static function (array $variables): never {
                throw new \RuntimeException('Oracle condition', 1766400002);
            }),
        ];
    }
}
