<?php

declare(strict_types=1);

namespace TYPO3Tests\RustOracleTasks\Command;

use Symfony\Component\Console\Attribute\AsCommand;
use Symfony\Component\Console\Command\Command;
use Symfony\Component\Console\Input\InputArgument;
use Symfony\Component\Console\Input\InputInterface;
use Symfony\Component\Console\Input\InputOption;
use Symfony\Component\Console\Output\OutputInterface;
use TYPO3\CMS\Core\Registry;

#[AsCommand('oracle:note', 'Notes its arguments')]
class NotingCommand extends Command
{
    public function __construct(private readonly Registry $registry)
    {
        parent::__construct();
    }

    protected function configure(): void
    {
        $this
            ->addArgument('name', InputArgument::REQUIRED, 'A name')
            ->addArgument('more', InputArgument::OPTIONAL | InputArgument::IS_ARRAY, 'More names')
            ->addOption('flag', 'f', InputOption::VALUE_NONE, 'A flag')
            ->addOption('level', 'l', InputOption::VALUE_REQUIRED, 'A level', 'low')
            ->addOption('tag', 't', InputOption::VALUE_REQUIRED | InputOption::VALUE_IS_ARRAY, 'Tags')
            ->addOption('maybe', null, InputOption::VALUE_OPTIONAL, 'Maybe a value')
            ->addOption('code', null, InputOption::VALUE_REQUIRED, 'The exit code', 0);
    }

    protected function execute(InputInterface $input, OutputInterface $output): int
    {
        $output->writeln('Never seen in a task');
        $options = array_intersect_key($input->getOptions(), ['flag' => 1, 'level' => 1, 'tag' => 1, 'maybe' => 1, 'code' => 1]);
        $runs = $this->registry->get('rust_oracle_tasks', 'commands', []);
        $runs[] = [$input->getArgument('name'), $input->getArgument('more'), $options, $input->isInteractive()];
        $this->registry->set('rust_oracle_tasks', 'commands', $runs);
        return (int)$input->getOption('code');
    }
}
