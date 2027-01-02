// Only the target's linker and instruction selector are present in the kit.
#include "lld/Common/Driver.h"
#include "llvm/AsmParser/Parser.h"
#include "llvm/Bitcode/BitcodeWriter.h"
#include "llvm/IR/LLVMContext.h"
#include "llvm/IR/Module.h"
#include "llvm/IR/Verifier.h"
#include "llvm/MC/TargetRegistry.h"
#include "llvm/Support/CrashRecoveryContext.h"
#include "llvm/Support/SourceMgr.h"
#include "llvm/Support/TargetSelect.h"
#include "llvm/Support/raw_ostream.h"
#include "llvm/Target/TargetMachine.h"
#include <algorithm>
#include <cstring>
#include <memory>

#if defined(PANDA_LLD_MACHO)
LLD_HAS_DRIVER(macho)
static const lld::DriverDef driver{lld::Darwin, &lld::macho::link};
#elif defined(PANDA_LLD_COFF)
LLD_HAS_DRIVER(coff)
static const lld::DriverDef driver{lld::WinLink, &lld::coff::link};
#elif defined(PANDA_LLD_ELF)
LLD_HAS_DRIVER(elf)
static const lld::DriverDef driver{lld::Gnu, &lld::elf::link};
#else
#error Unsupported Panda host
#endif

static int failure(llvm::StringRef message, unsigned char *error, size_t capacity) {
    if (capacity) {
        size_t size = std::min(capacity - 1, message.size());
        if (size)
            std::memcpy(error, message.data(), size);
        error[size] = 0;
    }
    return 1;
}

extern "C" int panda_assemble(const char *ir, const char *destination,
                              unsigned char *error, size_t capacity) {
    llvm::LLVMContext context;
    llvm::SMDiagnostic diagnostic;
    auto module = llvm::parseAssemblyString(ir, diagnostic, context);
    std::string message;
    llvm::raw_string_ostream out(message);
    if (!module) {
        diagnostic.print("panda", out);
        return failure(message, error, capacity);
    }
    // LLD needs the target's data layout before reading the bitcode symbol
    // table, including platform-specific name mangling and alignment.
    static const bool failed = llvm::InitializeNativeTarget();
    if (failed)
        return failure("LLVM native target unavailable", error, capacity);
    const auto &triple = module->getTargetTriple();
    const auto *target = llvm::TargetRegistry::lookupTarget(triple, message);
    if (!target)
        return failure(message, error, capacity);
    std::unique_ptr<llvm::TargetMachine> machine(target->createTargetMachine(
        triple, "generic", "", llvm::TargetOptions(), llvm::Reloc::PIC_));
    if (!machine)
        return failure("LLVM target machine unavailable", error, capacity);
    module->setDataLayout(machine->createDataLayout());
    if (llvm::verifyModule(*module, &out))
        return failure(message, error, capacity);
    std::error_code ec;
    llvm::raw_fd_ostream file(destination, ec);
    if (ec)
        return failure(ec.message(), error, capacity);
    llvm::WriteBitcodeToFile(*module, file);
    file.close();
    if (file.has_error()) {
        ec = file.error();
        file.clear_error();
        return failure(ec.message(), error, capacity);
    }
    return 0;
}

extern "C" int panda_link(size_t argc, const char *const *argv,
                          unsigned char *error, size_t capacity) {
    std::string message;
    llvm::raw_string_ostream diagnostics(message);
    // LLD's fatal paths call exitLld. Its library entry catches those paths
    // only with crash recovery enabled. Return to Rust for staged-file cleanup.
    llvm::CrashRecoveryContext::Enable();
    auto result = lld::lldMain({argv, argc}, diagnostics, diagnostics, {driver});
    llvm::CrashRecoveryContext::Disable();
    if (!result.canRunAgain) {
        if (message.empty())
            message = "LLD could not recover from a fatal error";
        failure(message, error, capacity);
        return -1;
    }
    if (result.retCode) {
        if (message.empty())
            message = "LLD rejected the link";
        return failure(message, error, capacity);
    }
    return 0;
}
