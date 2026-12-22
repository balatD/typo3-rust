<?php

/*
 * Class features the blog_example fixture extension does not use.
 */

namespace TYPO3Rust\ExtbaseOracle;

use Psr\Http\Message\ResponseInterface;
use TYPO3\CMS\Core\Resource\Enum\DuplicationBehavior;
use TYPO3\CMS\Extbase\Attribute\Authorize;
use TYPO3\CMS\Extbase\Attribute\FileUpload;
use TYPO3\CMS\Extbase\Attribute\IgnoreValidation;
use TYPO3\CMS\Extbase\Attribute\ORM\Transient;
use TYPO3\CMS\Extbase\Attribute\RateLimit;
use TYPO3\CMS\Extbase\Attribute\Validate;
use TYPO3\CMS\Extbase\Domain\Model\FileReference;
use TYPO3\CMS\Extbase\DomainObject\AbstractEntity;
use TYPO3\CMS\Extbase\Mvc\Controller\ActionController;

class Showcase extends AbstractEntity
{
    public string $open = 'open';

    #[Transient]
    protected float $ratio = 0.5;

    #[FileUpload(
        validation: ['required' => true, 'maxFiles' => 1],
        uploadFolder: '1:/user_upload/',
        addRandomSuffix: false,
        duplicationBehavior: DuplicationBehavior::RENAME,
    )]
    protected ?FileReference $file = null;

    /** @var string[] */
    protected array $words = [];

    /** @var array<int, Showcase> */
    protected array $children = [];

    protected array $list = [];

    protected mixed $anything = null;

    protected iterable $items = [];

    #[Validate('int')]
    #[Validate('\TYPO3Tests\BlogExample\Domain\Validator\PostValidator')]
    protected int|string|null $either = null;

    private string $secret = 'secret';

    public function getRatio(): float
    {
        return $this->ratio;
    }

    public function isReady(): bool
    {
        return true;
    }

    public function hasFile(): bool
    {
        return $this->file !== null;
    }

    public function getSecret(): string
    {
        return $this->secret;
    }

    protected function getHidden(): string
    {
        return 'hidden';
    }

    public function setParent(Showcase $parent, bool $deep = false): void {}
}

class ExtendedShowcase extends Showcase
{
    protected float $ratio = 1.5;

    protected string $extra = 'extra';

    public function getExtra(): string
    {
        return $this->extra;
    }
}

class ShowcaseController extends ActionController
{
    public function updateAction(
        #[Validate('NotEmpty')]
        #[Validate('StringLength', ['minimum' => 3])]
        string $title,
        #[IgnoreValidation]
        ?Showcase $showcase = null,
        int $page = 1,
        array $filter = ['a' => 1],
    ): ResponseInterface {
        return $this->htmlResponse();
    }

    #[Authorize(requireLogin: true, requireGroups: [1, 'editors'])]
    #[Authorize(callback: 'checkAccess')]
    #[Authorize(callback: [Showcase::class, 'isReady'])]
    #[RateLimit(limit: 3, interval: '1 minute')]
    public function deleteAction(Showcase $showcase): ResponseInterface
    {
        return $this->htmlResponse();
    }
}
