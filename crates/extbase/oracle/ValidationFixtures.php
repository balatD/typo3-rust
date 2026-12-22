<?php

declare(strict_types=1);

namespace TYPO3Rust\ExtbaseOracle;

use Symfony\Component\Validator\Constraints as Assert;
use TYPO3\CMS\Extbase\Attribute as Extbase;
use TYPO3\CMS\Extbase\DomainObject\AbstractEntity;
use TYPO3\CMS\Extbase\Persistence\ObjectStorage;

/*
 * Models for the validation of objects that refer to each other. tests/validation.rs declares
 * them.
 */

class Node extends AbstractEntity
{
    #[Extbase\Validate(validator: 'NotEmpty')]
    protected string $title = '';

    /** @var ObjectStorage<Node> */
    protected ObjectStorage $children;

    protected ?Leaf $leaf = null;

    #[Extbase\Validate(validator: 'StringLength', options: ['maximum' => 5])]
    protected string $note = '';

    public function __construct(string $title = '', string $note = '')
    {
        $this->title = $title;
        $this->note = $note;
        $this->children = new ObjectStorage();
    }

    public function getTitle(): string
    {
        return $this->title;
    }

    public function getChildren(): ObjectStorage
    {
        return $this->children;
    }

    public function getLeaf(): ?Leaf
    {
        return $this->leaf;
    }

    public function setLeaf(?Leaf $leaf): void
    {
        $this->leaf = $leaf;
    }

    public function getNote(): string
    {
        return $this->note;
    }
}

class Leaf extends AbstractEntity
{
    #[Extbase\Validate(validator: 'NotEmpty')]
    protected string $name = '';

    protected ?Node $node = null;

    protected ?\DateTime $date = null;

    #[Extbase\ORM\Transient]
    protected ?Node $hidden = null;

    #[Extbase\ORM\Transient]
    #[Extbase\Validate(validator: 'NumberRange', options: ['minimum' => 1, 'maximum' => 3])]
    protected int $rank = 1;

    public function __construct(string $name = '', int $rank = 1)
    {
        $this->name = $name;
        $this->rank = $rank;
    }

    public function getName(): string
    {
        return $this->name;
    }

    public function getNode(): ?Node
    {
        return $this->node;
    }

    public function setNode(?Node $node): void
    {
        $this->node = $node;
    }

    public function getDate(): ?\DateTime
    {
        return $this->date;
    }

    public function getRank(): int
    {
        return $this->rank;
    }
}

class WithoutGetter extends AbstractEntity
{
    #[Extbase\Validate(validator: 'NotEmpty')]
    protected string $name = 'x';
}

class WithoutType extends AbstractEntity
{
    protected $name;
}

class WrongOption extends AbstractEntity
{
    #[Extbase\Validate(validator: 'NotEmpty', options: ['minimum' => 1])]
    public string $name = '';
}

class UnknownValidator extends AbstractEntity
{
    #[Extbase\Validate(validator: 'Missing')]
    public string $name = '';
}

class Constrained extends AbstractEntity
{
    #[Extbase\Validate(validator: 'NotEmpty')]
    #[Assert\Length(min: 2, max: 4, minMessage: 'At least {{ limit }}, not {{ value_length }}: {{ value }}')]
    #[Extbase\Validate(validator: 'StringLength', options: ['maximum' => 3])]
    public string $name = '';

    public function __construct(string $name = '')
    {
        $this->name = $name;
    }
}
