<?php

/*
 * ViewHelpers registered as `test:` in the oracle, mirrored in tests/oracle.rs to exercise
 * the API that TYPO3 and site packages implement: tag-based and condition ViewHelpers and
 * the escaping flags.
 */

namespace OracleTest;

use TYPO3Fluid\Fluid\Core\Rendering\RenderingContextInterface;
use TYPO3Fluid\Fluid\Core\ViewHelper\AbstractConditionViewHelper;
use TYPO3Fluid\Fluid\Core\ViewHelper\AbstractTagBasedViewHelper;
use TYPO3Fluid\Fluid\Core\ViewHelper\AbstractViewHelper;

final class LinkViewHelper extends AbstractTagBasedViewHelper
{
    protected $tagName = 'a';

    public function initializeArguments(): void
    {
        parent::initializeArguments();
        $this->registerArgument('href', 'string', 'Target');
        $this->registerArgument('forceClosing', 'bool', 'Always render a closing tag', false, false);
        $this->registerArgument('ignoreEmpty', 'bool', 'Skip empty attributes', false, false);
    }

    public function render(): string
    {
        $this->tag->ignoreEmptyAttributes($this->arguments['ignoreEmpty']);
        if ($this->arguments['href'] !== null) {
            $this->tag->addAttribute('href', $this->arguments['href']);
        }
        $this->tag->forceClosingTag($this->arguments['forceClosing']);
        $content = $this->renderChildren();
        if ($content !== null) {
            $this->tag->setContent((string)$content);
        }
        return $this->tag->render();
    }
}

final class IsEvenViewHelper extends AbstractConditionViewHelper
{
    public function initializeArguments(): void
    {
        parent::initializeArguments();
        $this->registerArgument('value', 'int', 'The number', true);
    }

    public static function verdict(array $arguments, RenderingContextInterface $renderingContext): bool
    {
        return $arguments['value'] % 2 === 0;
    }
}

abstract class AbstractEchoViewHelper extends AbstractViewHelper
{
    public function initializeArguments(): void
    {
        $this->registerArgument('value', 'mixed', 'Content');
        $this->registerArgument('escaped', 'mixed', 'An escaped argument', false, null, true);
        $this->registerArgument('unescaped', 'mixed', 'An unescaped argument', false, null, false);
    }

    public function getContentArgumentName(): string
    {
        return 'value';
    }

    public function render(): string
    {
        return '[' . $this->arguments['escaped'] . '|' . $this->arguments['unescaped'] . '|' . $this->renderChildren() . ']';
    }
}

final class EchoViewHelper extends AbstractEchoViewHelper {}

final class EchoRawViewHelper extends AbstractEchoViewHelper
{
    protected $escapeOutput = false;
}

final class EchoChildrenViewHelper extends AbstractEchoViewHelper
{
    protected $escapeOutput = false;
    protected $escapeChildren = true;
}

final class EchoUnescapedChildrenViewHelper extends AbstractEchoViewHelper
{
    protected $escapeChildren = false;
}
