<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleExtbase\Controller;

use Psr\Http\Message\ResponseInterface;
use TYPO3\CMS\Extbase\Http\ForwardResponse;
use TYPO3\CMS\Extbase\Mvc\Controller\ActionController;
use TYPO3Tests\ActionControllerArgumentTest\Domain\Model\Model;
use TYPO3Tests\ActionControllerArgumentTest\Domain\Model\ModelDto;

/**
 * Forwards objects to the actions of `ArgumentTestController`, as upstream's
 * `ActionControllerArgumentTest` does.
 */
class PresetController extends ActionController
{
    public function modelAction(): ResponseInterface
    {
        return $this->preset('inputPresetModel', (new Model())->setValue('preset'));
    }

    public function dtoAction(): ResponseInterface
    {
        return $this->preset('inputPresetDto', (new ModelDto())->setValue('preset'));
    }

    private function preset(string $action, object $preset): ResponseInterface
    {
        return (new ForwardResponse($action))->withControllerName('ArgumentTest')->withArguments(['preset' => $preset]);
    }
}
