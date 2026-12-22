<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleExtbase\Controller;

use Psr\Http\Message\ResponseInterface;
use TYPO3\CMS\Extbase\Mvc\Controller\ActionController;
use TYPO3\CMS\Extbase\Mvc\View\JsonView;

class JsonController extends ActionController
{
    protected ?string $defaultViewObjectName = JsonView::class;

    public function valuesAction(): ResponseInterface
    {
        $this->view->assign('value', ['a' => 1, 'ü' => 'ö/', 'list' => [1.5, null, true], 'hidden' => 'x']);
        $this->view->setConfiguration(['value' => ['_exclude' => ['hidden']]]);
        return $this->jsonResponse();
    }

    public function namedAction(): ResponseInterface
    {
        $this->view->assignMultiple([
            'one' => ['x' => ['p' => 1, 'q' => 2], 'y' => ['p' => 3, 'q' => 4]],
            'two' => 'second',
            'three' => ['a' => 1, 'b' => 2],
        ]);
        $this->view->setVariablesToRender(['one', 'two', 'three', 'missing', 'settings']);
        $this->view->setConfiguration([
            'one' => ['_descendAll' => ['_only' => ['q']]],
            'three' => ['_only' => ['b']],
        ]);
        return $this->jsonResponse();
    }
}
