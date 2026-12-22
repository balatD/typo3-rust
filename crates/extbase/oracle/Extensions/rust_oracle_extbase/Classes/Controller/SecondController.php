<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleExtbase\Controller;

use Psr\Http\Message\ResponseInterface;
use TYPO3\CMS\Extbase\Mvc\Controller\ActionController;

class SecondController extends ActionController
{
    public function indexAction(): ResponseInterface
    {
        return $this->htmlResponse('second index');
    }

    public function showAction(): ResponseInterface
    {
        return $this->htmlResponse(
            'show ' . $this->request->getPluginName() . ' '
            . json_encode(array_diff_key($this->request->getArguments(), ['token' => 1]))
        );
    }
}
