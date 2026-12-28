<?php

namespace TYPO3Tests\RustOracleNodes;

use TYPO3\CMS\Backend\Form\AbstractNode;

final class ForbiddenInformation extends AbstractNode
{
    public function render(): array
    {
        return ['html' => '<h1>Not allowed here</h1>'];
    }
}
