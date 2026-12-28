<?php

namespace TYPO3Tests\RustOracleNodes;

use TYPO3\CMS\Backend\Form\AbstractNode;

final class EmptyElement extends AbstractNode
{
    public function render(): array
    {
        return $this->data['command'] === 'new' ? [] : ['html' => '<p>exists</p>'];
    }
}
