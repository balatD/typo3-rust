<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleRedirects;

use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use Symfony\Component\Console\Input\ArgvInput;
use Symfony\Component\Console\Output\BufferedOutput;
use TYPO3\CMS\Backend\Attribute\AsController;
use TYPO3\CMS\Core\Console\CommandRegistry;
use TYPO3\CMS\Core\Http\JsonResponse;

/**
 * Runs a console command, so that requests record what it does. The Rust side is in
 * `crates/redirects/tests/listeners/mod.rs`.
 */
#[AsController]
final readonly class CommandController
{
    public function __construct(private CommandRegistry $commands) {}

    public function run(ServerRequestInterface $request): ResponseInterface
    {
        $body = $request->getParsedBody();
        $output = new BufferedOutput();
        try {
            $code = $this->commands->get($body['command'])->run(new ArgvInput(['typo3', ...($body['tokens'] ?? [])]), $output);
            return new JsonResponse(['code' => $code, 'output' => $output->fetch()]);
        } catch (\Doctrine\DBAL\Exception $exception) {
            // The Rust code says less about the class and hides the values in the message
            return new JsonResponse(['exception' => \Doctrine\DBAL\Exception::class, 'code' => $exception->getCode()]);
        } catch (\Throwable $exception) {
            return new JsonResponse(['exception' => get_class($exception), 'code' => $exception->getCode(), 'message' => $exception->getMessage()]);
        }
    }
}
